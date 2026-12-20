use crate::{Failure, input::spacing};
use std::borrow::Cow;

fn halfwidth(c: char) -> char {
    match c {
        '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ' => char::from_u32(c as u32 - 0xfee0).unwrap(),
        _ => c,
    }
}

fn invisible(c: char) -> bool {
    spacing(c) || matches!(c, '\u{200b}'..='\u{200d}' | '\u{2060}')
}

fn otp_chars(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars()
        .filter(|&c| !invisible(c) && !matches!(c, '-' | '－'))
        .map(halfwidth)
}

/// Short-lived form data. No Debug, Display or state-machine storage.
pub struct FactorCode<'a>(Cow<'a, str>);

impl<'a> FactorCode<'a> {
    pub fn parse(text: &'a str, backup: bool) -> Result<Self, Failure> {
        if backup {
            let text = text.trim_matches(spacing);
            return if text.is_empty() {
                Err(Failure::InvalidBackup)
            } else {
                Ok(Self(Cow::Borrowed(text)))
            };
        }
        // Do not truncate a seven-digit code to an apparently valid one.
        let cleaned: String = otp_chars(text).take(7).collect();
        if cleaned.len() == 6 && cleaned.bytes().all(|b| b.is_ascii_digit()) {
            Ok(Self(Cow::Owned(cleaned)))
        } else {
            Err(Failure::InvalidFactor)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

pub fn normalize_email_code(text: &str) -> String {
    let mut code: String = otp_chars(text).take(6).collect();
    if code.len() == 6 && code.bytes().all(|b| b.is_ascii_hexdigit()) {
        code.make_ascii_lowercase();
    }
    code
}

pub fn pasted_email_code(text: &str) -> Option<String> {
    fn pick(source: &str) -> Option<String> {
        let mut exact = source
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| word.len() == 6);
        let first = exact.next()?;
        let picked = std::iter::once(first)
            .chain(exact)
            .find(|s| s.bytes().any(|b| b.is_ascii_digit()))
            .unwrap_or(first);
        Some(normalize_email_code(picked))
    }
    let separated: String = text
        .chars()
        .filter(|&c| !invisible(c) || spacing(c))
        .map(halfwidth)
        .collect();
    pick(&separated).or_else(|| pick(&otp_chars(text).collect::<String>()))
}

/// The cursor offset is a Unicode scalar index in the new, unfiltered text.
/// In a full field, replace the character under the caret instead of shifting
/// the last character out.
pub fn edit_email_code(previous: &str, raw: &str, cursor: usize) -> (String, usize) {
    let prefix: String = raw.chars().take(cursor).collect();
    let caret = otp_chars(&prefix).count();
    let mut chars: Vec<_> = otp_chars(raw).collect();
    let overflow = chars.len().saturating_sub(6);
    if overflow > 0 && previous.chars().count() >= 6 {
        chars.drain(caret..(caret + overflow).min(chars.len()));
    }
    (
        normalize_email_code(&chars.into_iter().collect::<String>()),
        caret.min(6),
    )
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RecoverySource {
    Code,
    Link,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RecoveryError {
    Empty,
    Whitespace,
    InvalidLink,
    InvalidScheme,
    WrongOrigin,
    MissingCode,
    DuplicateCode,
    InvalidCode,
}

impl RecoveryError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "请粘贴邮件里的重置码或链接",
            Self::Whitespace => "重置码不能包含空格或换行，请重新复制",
            Self::InvalidLink => "链接格式不完整，请重新复制邮件中的链接",
            Self::InvalidScheme => "只支持邮件中的 HTTP 或 HTTPS 链接",
            Self::WrongOrigin => "重置链接不属于所选账号来源，请使用该账号的重置邮件",
            Self::MissingCode => "链接中没有重置码，请复制邮件中的完整链接",
            Self::DuplicateCode => "链接中包含多个重置码，请重新获取邮件",
            Self::InvalidCode => "链接中的重置码为空或包含空格，请重新获取邮件",
        }
    }
}

fn decode_parameter(raw: &str) -> Option<String> {
    let mut bytes = raw.bytes();
    let mut data = Vec::with_capacity(raw.len());
    while let Some(c) = bytes.next() {
        data.push(match c {
            b'+' => b' ',
            b'%' => {
                let hi = (bytes.next()? as char).to_digit(16)?;
                let lo = (bytes.next()? as char).to_digit(16)?;
                (hi * 16 + lo) as u8
            }
            _ => c,
        });
    }
    String::from_utf8(data).ok()
}

pub(crate) fn query_values<'a>(query: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    query
        .split('#')
        .next()
        .unwrap_or_default()
        .split('&')
        .filter_map(move |part| {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            (decode_parameter(key).as_deref() == Some(name)).then_some(value)
        })
}

pub(crate) fn invitation_parameter(query: &str) -> Option<String> {
    decode_parameter(query_values(query, "aff").next()?).map(|s| s.trim_matches(spacing).to_owned())
}

// Only recognize the exact configured ASCII origin. This input is never
// navigated to or fetched. Refuse credentials, ambiguous separators and
// non-canonical authority syntax instead of attempting browser URL repair.
fn origin_parts(url: &str) -> Result<(&str, &str, &str), RecoveryError> {
    let (scheme, tail) = url.split_once("://").ok_or(RecoveryError::InvalidLink)?;
    let default_port = if scheme.eq_ignore_ascii_case("https") {
        ":443"
    } else if scheme.eq_ignore_ascii_case("http") {
        ":80"
    } else {
        return Err(RecoveryError::InvalidScheme);
    };
    let end = tail.find(['/', '?', '#']).unwrap_or(tail.len());
    let authority = &tail[..end];
    if authority.is_empty()
        || !authority
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
    {
        return Err(RecoveryError::InvalidLink);
    }
    Ok((
        scheme,
        authority.strip_suffix(default_port).unwrap_or(authority),
        &tail[end..],
    ))
}

/// The caller supplies the trusted primary account origin, never a value
/// taken from the pasted email. Return no reset code or navigable URL.
pub fn validate_recovery_code(
    text: &str,
    expected_origin: &str,
) -> Result<RecoverySource, RecoveryError> {
    use RecoveryError::*;
    let text = text.trim_matches(spacing);
    if text.is_empty() {
        return Err(Empty);
    }
    if text.contains(spacing) || text.chars().any(char::is_control) {
        return Err(Whitespace);
    }
    if text.starts_with("//") || text.contains('\\') {
        return Err(InvalidLink);
    }
    let Some((scheme, _)) = text.split_once(':') else {
        return Ok(RecoverySource::Code);
    };
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return Err(InvalidScheme);
    }
    let (scheme, authority, path) = origin_parts(text)?;
    let (trusted_scheme, trusted_authority, rest) = origin_parts(expected_origin)?;
    if !matches!(rest, "" | "/")
        || !scheme.eq_ignore_ascii_case(trusted_scheme)
        || !authority.eq_ignore_ascii_case(trusted_authority)
    {
        return Err(WrongOrigin);
    }
    let before_fragment = path.split('#').next().unwrap_or_default();
    let query = before_fragment.split_once('?').ok_or(MissingCode)?.1;
    let mut values = query_values(query, "token");
    let value = values.next().ok_or(MissingCode)?;
    if values.next().is_some() {
        return Err(DuplicateCode);
    }
    let decoded = decode_parameter(value).ok_or(InvalidCode)?;
    if decoded.is_empty() || decoded.contains(spacing) || decoded.chars().any(char::is_control) {
        return Err(InvalidCode);
    }
    Ok(RecoverySource::Link)
}
