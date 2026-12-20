use crate::Failure;

pub(crate) fn spacing(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

pub fn normalize_email(value: &str) -> String {
    value
        .trim_matches(spacing)
        .chars()
        .map(|c| match c {
            '＠' | '﹫' => '@',
            '。' | '．' | '｡' => '.',
            _ => c,
        })
        .collect()
}

/// Match the desktop form, not an RFC mailbox parser.
pub fn is_email(value: &str) -> bool {
    let value = value.trim_matches(spacing);
    let Some((name, domain)) = value.split_once('@') else {
        return false;
    };
    !name.is_empty()
        && !domain.contains('@')
        && !value.contains(spacing)
        && domain
            .char_indices()
            .any(|(i, c)| c == '.' && i > 0 && i + 1 < domain.len())
}

pub fn normalize_login_account(value: &str) -> String {
    let email = normalize_email(value);
    if is_email(&email) {
        email
    } else {
        value.trim_matches(spacing).to_owned()
    }
}

/// A lookup key only. Use the original case for the submitted login.
pub fn normalize_login_identifier(value: &str) -> Result<String, Failure> {
    if value.trim_matches(spacing).is_empty()
        || value.chars().any(|c| c.is_ascii_control())
        || value.encode_utf16().count() > 256
    {
        return Err(Failure::InvalidIdentifier);
    }
    let normalized = normalize_login_account(value);
    Ok(if is_email(&normalized) {
        normalized.to_lowercase()
    } else {
        normalized
    })
}

pub fn recovery_email(login: &str) -> Option<String> {
    let email = normalize_email(login);
    is_email(&email).then_some(email)
}

pub fn username_from_email(email: &str) -> String {
    normalize_email(email)
        .chars()
        .take_while(|&c| c != '@')
        .take(20)
        .collect()
}

// Only one typo is eligible, including swapping adjacent letters. Avoid a
// quadratic distance matrix for arbitrarily long pasted addresses.
fn one_typo(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let i = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Less => a[i..] == b[i + 1..],
        std::cmp::Ordering::Greater => a[i + 1..] == b[i..],
        std::cmp::Ordering::Equal => {
            i < a.len()
                && (a[i + 1..] == b[i + 1..]
                    || (i + 1 < a.len()
                        && a[i] == b[i + 1]
                        && b[i] == a[i + 1]
                        && a[i + 2..] == b[i + 2..]))
        }
    }
}

/// Suggestions never block a second attempt with the same spelling.
pub fn suggest_email_correction(value: &str) -> Option<String> {
    const DOMAINS: &[&str] = &[
        "qq", "163", "126", "sina", "foxmail", "gmail", "outlook", "hotmail", "yeah", "139",
    ];
    let email = recovery_email(value)?;
    let (local, domain) = email.split_once('@')?;
    let domain = domain.to_ascii_lowercase();
    if matches!(domain.as_str(), "mail.com" | "email.com") {
        return None;
    }
    let (name, suffix) = domain.rsplit_once('.')?;
    let provider = if DOMAINS.contains(&name) {
        name
    } else {
        if name.len() < 4 || !name.bytes().all(|b| b.is_ascii_lowercase()) {
            return None;
        }
        let mut choices = DOMAINS
            .iter()
            .copied()
            .filter(|n| n.len() >= 4 && one_typo(n, name));
        let candidate = choices.next()?;
        if choices.next().is_some() {
            return None;
        }
        candidate
    };
    let expected = if provider == "yeah" { "net" } else { "com" };
    let plausible = suffix == expected
        || match expected {
            "net" => matches!(suffix, "ne" | "nte" | "nt" | "met" | "bet" | "nett"),
            _ => {
                matches!(
                    suffix,
                    "con"
                        | "cm"
                        | "co"
                        | "cmo"
                        | "ocm"
                        | "om"
                        | "comm"
                        | "cpm"
                        | "vom"
                        | "xom"
                        | "coom"
                ) || (provider == "qq" && suffix == "cn")
            }
        };
    (plausible && (provider != name || suffix != expected))
        .then(|| format!("{local}@{provider}.{expected}"))
}
