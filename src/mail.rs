//! Reads an e-mail file (.eml, RFC 822 / MIME) into a read-only text copy:
//! subject, from, to, cc, date and the text. Attachments are left out; only
//! their names are kept.

use crate::model::MailCopy;

pub fn parse_eml(raw: &[u8]) -> MailCopy {
    let (headers, body) = split_head(raw);
    let mut mail = MailCopy {
        subject: header(&headers, "subject").map(|v| decode_words(&v)).unwrap_or_default(),
        from: header(&headers, "from").map(|v| decode_words(&v)).unwrap_or_default(),
        to: header(&headers, "to").map(|v| decode_words(&v)).unwrap_or_default(),
        cc: header(&headers, "cc").map(|v| decode_words(&v)).unwrap_or_default(),
        date: header(&headers, "date").unwrap_or_default(),
        ..Default::default()
    };
    let mut plain = None;
    let mut html = None;
    walk_part(&headers, body, &mut plain, &mut html, &mut mail.attachments, 0);
    mail.body = match (plain, html) {
        (Some(p), _) if !p.trim().is_empty() => p,
        (_, Some(h)) => html_to_text(&h),
        (Some(p), None) => p,
        (None, None) => String::new(),
    };
    mail.body = tidy(&mail.body);
    mail
}

/// Headers (unfolded, name lower-cased) and the raw body.
fn split_head(raw: &[u8]) -> (Vec<(String, String)>, &[u8]) {
    let mut cut = raw.len();
    let mut body_start = raw.len();
    for i in 0..raw.len() {
        if raw[i..].starts_with(b"\r\n\r\n") {
            cut = i;
            body_start = i + 4;
            break;
        }
        if raw[i..].starts_with(b"\n\n") {
            cut = i;
            body_start = i + 2;
            break;
        }
    }
    let head = String::from_utf8_lossy(&raw[..cut]).replace("\r\n", "\n");
    let mut out: Vec<(String, String)> = Vec::new();
    for line in head.split('\n') {
        if (line.starts_with(' ') || line.starts_with('\t')) && !out.is_empty() {
            let last = out.last_mut().unwrap();
            last.1.push(' ');
            last.1.push_str(line.trim());
        } else if let Some((k, v)) = line.split_once(':') {
            out.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    (out, &raw[body_start.min(raw.len())..])
}

fn header(h: &[(String, String)], name: &str) -> Option<String> {
    h.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
}

/// A parameter of a header value, e.g. `boundary` of Content-Type.
fn param(value: &str, name: &str) -> Option<String> {
    for part in value.split(';').skip(1) {
        if let Some((k, v)) = part.split_once('=') {
            let k = k.trim().to_ascii_lowercase();
            if k == name || k == format!("{name}*") {
                let v = v.trim().trim_matches('"').to_string();
                // RFC 2231 form: utf-8''name%20with%20spaces
                if let Some((_, rest)) = v.split_once("''") {
                    return Some(percent_decode(rest));
                }
                return Some(decode_words(&v));
            }
        }
    }
    None
}

fn walk_part(
    headers: &[(String, String)],
    body: &[u8],
    plain: &mut Option<String>,
    html: &mut Option<String>,
    attachments: &mut Vec<String>,
    depth: u32,
) {
    let ctype = header(headers, "content-type").unwrap_or_else(|| "text/plain".into());
    let mime = ctype.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let disp = header(headers, "content-disposition").unwrap_or_default();
    let name = param(&disp, "filename").or_else(|| param(&ctype, "name"));
    let is_attachment = disp.to_ascii_lowercase().starts_with("attachment") || (name.is_some() && !mime.starts_with("multipart/"));

    if mime.starts_with("multipart/") && depth < 12 {
        let Some(boundary) = param(&ctype, "boundary") else { return };
        let sep = format!("--{boundary}");
        for chunk in split_bytes(body, sep.as_bytes()).into_iter().skip(1) {
            if chunk.starts_with(b"--") {
                break;
            }
            let chunk = trim_leading_newline(chunk);
            let (h, b) = split_head(chunk);
            walk_part(&h, b, plain, html, attachments, depth + 1);
        }
        return;
    }
    if is_attachment {
        attachments.push(name.unwrap_or_else(|| mime.clone()));
        return;
    }
    if mime == "message/rfc822" && depth < 12 {
        let (h, b) = split_head(body);
        walk_part(&h, b, plain, html, attachments, depth + 1);
        return;
    }
    let enc = header(headers, "content-transfer-encoding").unwrap_or_default().to_ascii_lowercase();
    let bytes = match enc.trim() {
        "base64" => base64_decode(body),
        "quoted-printable" => qp_decode(body),
        _ => body.to_vec(),
    };
    let charset = param(&ctype, "charset").unwrap_or_else(|| "utf-8".into());
    let text = decode_charset(&bytes, &charset);
    if mime == "text/plain" && plain.is_none() {
        *plain = Some(text);
    } else if mime == "text/html" && html.is_none() {
        *html = Some(text);
    } else if !mime.starts_with("text/") {
        if let Some(n) = name {
            attachments.push(n);
        }
    }
}

fn trim_leading_newline(b: &[u8]) -> &[u8] {
    if b.starts_with(b"\r\n") {
        &b[2..]
    } else if b.starts_with(b"\n") {
        &b[1..]
    } else {
        b
    }
}

fn split_bytes<'a>(hay: &'a [u8], sep: &[u8]) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i + sep.len() <= hay.len() {
        if &hay[i..i + sep.len()] == sep {
            out.push(&hay[start..i]);
            i += sep.len();
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(&hay[start..]);
    out
}

fn decode_charset(bytes: &[u8], charset: &str) -> String {
    let cs = charset.trim().to_ascii_lowercase();
    if cs.contains("8859") || cs.contains("1252") || cs.contains("latin") || cs == "us-ascii" || cs == "ascii" {
        bytes.iter().map(|&b| b as char).collect()
    } else {
        match std::str::from_utf8(bytes) {
            Ok(s) => s.to_string(),
            // Not valid UTF-8: most likely Latin-1.
            Err(_) => bytes.iter().map(|&b| b as char).collect(),
        }
    }
}

pub fn base64_decode(input: &[u8]) -> Vec<u8> {
    fn val(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0;
    for &c in input {
        if c == b'=' {
            break;
        }
        let Some(v) = val(c) else { continue };
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

fn hexval(c: u8) -> Option<u8> {
    (c as char).to_digit(16).map(|d| d as u8)
}

pub fn qp_decode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let c = input[i];
        if c == b'=' {
            // Soft line break.
            if input[i + 1..].starts_with(b"\r\n") {
                i += 3;
                continue;
            }
            if input[i + 1..].starts_with(b"\n") {
                i += 2;
                continue;
            }
            if i + 2 < input.len() {
                if let (Some(a), Some(b)) = (hexval(input[i + 1]), hexval(input[i + 2])) {
                    out.push(a * 16 + b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(x), Some(y)) = (hexval(b[i + 1]), hexval(b[i + 2])) {
                out.push(x * 16 + y);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// RFC 2047 encoded words: `=?utf-8?Q?Gr=C3=BC=C3=9Fe?=`, `=?iso-8859-1?B?...?=`.
pub fn decode_words(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    let mut last_was_word = false;
    while let Some(start) = rest.find("=?") {
        let before = &rest[..start];
        let after = &rest[start + 2..];
        let parsed = (|| {
            let (charset, r) = after.split_once('?')?;
            let (enc, r) = r.split_once('?')?;
            let end = r.find("?=")?;
            let text = &r[..end];
            let bytes = match enc.to_ascii_lowercase().as_str() {
                "b" => base64_decode(text.as_bytes()),
                "q" => qp_decode(text.replace('_', " ").as_bytes()),
                _ => return None,
            };
            let consumed = charset.len() + 1 + enc.len() + 1 + end + 2;
            Some((decode_charset(&bytes, charset), consumed))
        })();
        match parsed {
            Some((text, consumed)) => {
                // Whitespace between two encoded words is dropped.
                if !(last_was_word && before.trim().is_empty()) {
                    out.push_str(before);
                }
                out.push_str(&text);
                rest = &after[consumed..];
                last_was_word = true;
            }
            None => {
                out.push_str(&rest[..start + 2]);
                rest = after;
                last_was_word = false;
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn html_to_text(html: &str) -> String {
    let mut s = html.to_string();
    // Drop blocks whose text is never shown.
    for tag in ["style", "script", "head", "title"] {
        loop {
            let lower = s.to_ascii_lowercase();
            let Some(a) = lower.find(&format!("<{tag}")) else { break };
            let close = format!("</{tag}>");
            let b = lower[a..].find(&close).map(|e| a + e + close.len()).unwrap_or(s.len());
            s.replace_range(a..b, "");
        }
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            let mut tag = String::new();
            for d in chars.by_ref() {
                if d == '>' {
                    break;
                }
                tag.push(d);
            }
            let name: String = tag
                .trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase();
            match name.as_str() {
                "br" | "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "h4" | "table" | "blockquote" => out.push('\n'),
                "td" | "th" => out.push('\t'),
                _ => {}
            }
        } else if c == '\n' || c == '\r' {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    decode_entities(&out)
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let end = tail[..tail.len().min(12)].find(';');
        let rep = end.and_then(|e| {
            let ent = &tail[1..e];
            let ch = match ent {
                "nbsp" => Some(' '),
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "auml" => Some('ä'),
                "ouml" => Some('ö'),
                "uuml" => Some('ü'),
                "Auml" => Some('Ä'),
                "Ouml" => Some('Ö'),
                "Uuml" => Some('Ü'),
                "szlig" => Some('ß'),
                "euro" => Some('€'),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            }?;
            Some((ch, e + 1))
        });
        match rep {
            Some((ch, n)) => {
                out.push(ch);
                rest = &tail[n..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Unix line ends, trailing spaces gone, at most one empty line in a row.
fn tidy(s: &str) -> String {
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::new();
    let mut blank = 0;
    for line in s.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simple_and_multipart() {
        let raw = b"From: =?utf-8?Q?J=C3=BCrgen?= <j@example.com>\r\nTo: a@example.com\r\nSubject: =?iso-8859-1?Q?Gr=FC=DFe?=\r\n folded\r\nDate: Mon, 30 Nov 2026 10:00:00 +0100\r\nContent-Type: multipart/mixed; boundary=\"XX\"\r\n\r\npreamble\r\n--XX\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n<p>Hallo&nbsp;Welt</p><p>Zweite =\r\nZeile =C3=A4</p>\r\n--XX\r\nContent-Type: application/pdf; name=\"rechnung.pdf\"\r\nContent-Disposition: attachment; filename=\"rechnung.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0=\r\n--XX--\r\n";
        let m = parse_eml(raw);
        assert_eq!(m.from, "Jürgen <j@example.com>");
        assert_eq!(m.subject, "Grüße folded");
        assert_eq!(m.attachments, vec!["rechnung.pdf".to_string()]);
        assert!(m.body.contains("Hallo Welt"));
        assert!(m.body.contains("Zweite Zeile ä"));
        assert!(!m.body.contains("JVBER"));
    }

    #[test]
    fn base64_text() {
        assert_eq!(base64_decode(b"SGFsbG8="), b"Hallo");
    }
}
