use percent_encoding_rfc3986::{NON_ALPHANUMERIC, utf8_percent_encode};
use std::io::BufRead;

pub struct Row {
    pub month: u32,
    pub day: u32,
    pub name: String,
    pub ukraine: bool,
}

/// Reads lines until a line consisting solely of "." (or EOF).
pub fn read_block(input: &mut impl BufRead) -> std::io::Result<Vec<String>> {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            break;
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.trim() == "." {
            break;
        }
        lines.push(line.to_string());
    }
    Ok(lines)
}

fn parse_date(s: &str) -> Option<(u32, u32)> {
    let parts: Vec<&str> = s.trim().split('/').collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let (m, d) = (parts[0].parse().ok()?, parts[1].parse().ok()?);
    if (1..=12).contains(&m) && (1..=31).contains(&d) {
        Some((m, d))
    } else {
        None
    }
}

pub fn parse_rows(lines: &[String]) -> Vec<Row> {
    lines.iter().filter_map(|l| parse_row(l)).collect()
}

fn parse_row(line: &str) -> Option<Row> {
    let cols: Vec<&str> = line.split('\t').collect();
    let (month, day) = cols.iter().find_map(|c| parse_date(c))?;
    let name = cols
        .iter()
        .map(|c| c.trim())
        .find(|c| !c.is_empty() && parse_date(c).is_none())?
        .to_string();
    let last = cols.last()?.trim();
    let mut chars = last.chars();
    let ukraine = matches!((chars.next(), chars.next()), (Some(c), None) if c.is_uppercase());
    Some(Row {
        month,
        day,
        name,
        ukraine,
    })
}

/// Splits pasted lines into addresses separated by blank lines.
pub fn parse_addresses(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for l in lines.iter().map(|l| l.trim()).chain(std::iter::once("")) {
        if l.is_empty() {
            if !cur.is_empty() {
                out.push(cur.join("\n"));
                cur.clear();
            }
        } else {
            cur.push(l);
        }
    }
    out
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != *cb);
            cur.push((prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Indexes of addresses, best match for the name first.
pub fn rank_addresses(name: &str, addresses: &[String]) -> Vec<usize> {
    let score = |a: &String| levenshtein(name, a) as i64 - a.chars().count() as i64;
    let mut idx: Vec<usize> = (0..addresses.len()).collect();
    idx.sort_by_key(|&i| score(&addresses[i]));
    idx
}

/// Name consists of plain 2 or 3 words, without parentheses etc.
pub fn is_plain_name(name: &str) -> bool {
    let n = name.split_whitespace().count();
    (2..=3).contains(&n) && name.chars().all(|c| c.is_alphabetic() || c.is_whitespace())
}

/// Approximate share of the name found in the address, in percent of the name's length.
pub fn match_percent(name: &str, address: &str) -> i64 {
    let len = name.chars().count() as i64;
    if len == 0 {
        return 0;
    }
    (address.chars().count() as i64 - levenshtein(name, address) as i64) * 100 / len
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A name word and its optional parenthesized part, e.g. "Kravtsova (Favorskaya)".
struct Word(String, Option<String>);

impl Word {
    fn full(&self) -> String {
        match &self.1 {
            Some(alt) => format!("{} ({alt})", self.0),
            None => self.0.clone(),
        }
    }
}

/// Split a name into words; a single-word "(...)" group stays with the preceding word; multi-word groups are dropped.
fn split_name(name: &str) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut rest = name.trim();
    while !rest.is_empty() {
        if let Some(inner) = rest.strip_prefix('(') {
            let (alt, tail) = match inner.find(')') {
                Some(i) => (&inner[..i], &inner[i + 1..]),
                None => (inner, ""),
            };
            let alt = alt.split_whitespace().collect::<Vec<_>>().join(" ");
            match words.last_mut() {
                _ if alt.contains(' ') => {}
                Some(w) if w.1.is_none() && !alt.is_empty() => w.1 = Some(alt),
                _ if !alt.is_empty() => words.push(Word(format!("({alt})"), None)),
                _ => {}
            }
            rest = tail.trim_start();
        } else {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '(')
                .unwrap_or(rest.len());
            words.push(Word(rest[..end].to_string(), None));
            rest = rest[end..].trim_start();
        }
    }
    words
}

/// Default (full name, short name) representations used in the post.
pub fn default_names(row: &Row) -> (String, String) {
    let t = crate::translit::transliterate(&row.name);
    let parts = split_name(&t);
    let (name, full_name) = match parts.as_slice() {
        [family, given, patronymic, ..] => {
            let initial = patronymic.0.chars().next().unwrap_or_default();
            let initial = match &patronymic.1 {
                Some(alt) => format!("{initial}. ({alt})"),
                None => format!("{initial}."),
            };
            (
                format!("{} {}", given.0, family.0),
                format!("{} {initial} {}", given.full(), family.full()),
            )
        }
        [family, given] => (
            format!("{} {}", given.0, family.0),
            format!("{} {}", given.full(), family.full()),
        ),
        [only] => (only.0.clone(), only.full()),
        _ => (t.clone(), t.clone()),
    };
    (full_name, name)
}

pub fn compose_post(row: &Row, address: &str) -> String {
    let (full_name, name) = default_names(row);
    compose_post_with(row, address, &full_name, &name)
}

pub fn compose_post_with(row: &Row, address: &str, full_name: &str, name: &str) -> String {
    let q = row
        .name
        .split_whitespace()
        .map(|w| utf8_percent_encode(w, NON_ALPHANUMERIC).to_string())
        .collect::<Vec<_>>()
        .join("+");
    let ua = if row.ukraine { " #Ukraine" } else { "" };
    format!(
        "Join me and wish {full_name}, #politicalPrisoner of #Russia, a #happyBirthday! ({} {}){ua}\n\nYou can e.g send a postcard to this address, like I did:\n\n{address}\n\nLearn more about {name}:\nhttps://memopzk.org/search/?q={q}",
        MONTHS[row.month as usize - 1],
        row.day
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows() {
        let l = vec![
            "10/11/26\t09/27/26\tМарченко Александр Владимирович\tTRUE\tNut\tTRUE\t\tU".to_string(),
            "10/10/26\t09/26/26\tУстюгов Туран Павлович\tTRUE\tSwan\tTRUE\t\t".to_string(),
        ];
        let r = parse_rows(&l);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].month, r[0].day, r[0].ukraine), (10, 11, true));
        assert_eq!(r[0].name, "Марченко Александр Владимирович");
        assert!(!r[1].ukraine);
    }

    #[test]
    fn block_and_addresses() {
        let mut inp = "a\r\n\r\n b \n.\nignored\n".as_bytes();
        let b = read_block(&mut inp).unwrap();
        assert_eq!(parse_addresses(&b), vec!["a", "b"]);
    }

    #[test]
    fn lev() {
        assert_eq!(levenshtein("kitten", "sitting"), 3);
        assert_eq!(levenshtein("", "abc"), 3);
    }

    #[test]
    fn plain_and_percent() {
        assert!(is_plain_name("Иван Иванов"));
        assert!(is_plain_name("Иванов Иван Юрьевич"));
        assert!(!is_plain_name("Иванов"));
        assert!(!is_plain_name("Иванов (Петров) Иван"));
        assert!(!is_plain_name("a b c d"));
        assert_eq!(match_percent("Иван Иванов", "Иван Иванов, 1990"), 100);
        assert_eq!(match_percent("ab cd", "xxxx"), -20);
    }

    #[test]
    fn ranking() {
        let a = vec!["xxxx\nОльга".to_string(), "Иван Иванов, 1990".to_string()];
        assert_eq!(rank_addresses("Иван Иванов", &a)[0], 1);
    }

    #[test]
    fn post() {
        let r = Row {
            month: 10,
            day: 10,
            name: "Азатьян Георгий Самвелович".into(),
            ukraine: true,
        };
        let p = compose_post(&r, "ADDR");
        assert!(p.starts_with("Join me and wish Georgiy S. Azat'yan, #politicalPrisoner of #Russia, a #happyBirthday! (Oct 10) #Ukraine\n\n"));
        assert!(p.contains("like I did:\n\nADDR\n\nLearn more about Georgiy Azat'yan:\n"));
        assert!(p.ends_with("?q=%D0%90%D0%B7%D0%B0%D1%82%D1%8C%D1%8F%D0%BD+%D0%93%D0%B5%D0%BE%D1%80%D0%B3%D0%B8%D0%B9+%D0%A1%D0%B0%D0%BC%D0%B2%D0%B5%D0%BB%D0%BE%D0%B2%D0%B8%D1%87"));
    }

    #[test]
    fn post_with_custom_names() {
        let r = Row {
            month: 1,
            day: 2,
            name: "Иванов Иван".into(),
            ukraine: false,
        };
        let p = compose_post_with(&r, "ADDR", "Vanya I.", "Vanya");
        assert!(p.starts_with("Join me and wish Vanya I., #politicalPrisoner"));
        assert!(p.contains("Learn more about Vanya:\n"));
    }

    fn post_for(name: &str) -> String {
        let r = Row {
            month: 1,
            day: 2,
            name: name.into(),
            ukraine: false,
        };
        compose_post(&r, "ADDR")
    }

    #[test]
    fn post_without_patronymic() {
        let p = post_for("Азатьян Георгий");
        assert!(p.starts_with("Join me and wish Georgiy Azat'yan, #politicalPrisoner"));
        assert!(p.contains("Learn more about Georgiy Azat'yan:\n"));
    }

    #[test]
    fn post_single_word_name() {
        let p = post_for("Азатьян");
        assert!(p.starts_with("Join me and wish Azat'yan, #politicalPrisoner"));
        assert!(p.contains("Learn more about Azat'yan:\n"));
    }

    #[test]
    fn post_patronymic_initial_translit() {
        let p = post_for("Щёлоков Юрий Щербакович");
        assert!(p.starts_with("Join me and wish Yuriy S. Schyolokov, #politicalPrisoner"));
        let p = post_for("Иванов Иван Юрьевич");
        assert!(p.starts_with("Join me and wish Ivan Y. Ivanov, #politicalPrisoner"));
        assert!(p.contains("Learn more about Ivan Ivanov:\n"));
    }

    #[test]
    fn post_parenthesized_parts() {
        let p = post_for("Кравцова (Фаворская) Антонина Юрьевна");
        assert!(p.starts_with(
            "Join me and wish Antonina Y. Kravtsova (Favorskaya), #politicalPrisoner"
        ));
        assert!(p.contains("Learn more about Antonina Kravtsova:\n"));
        let p = post_for("Иванов (Петров Сидоров) Иван Юрьевич");
        assert!(p.starts_with("Join me and wish Ivan Y. Ivanov, #politicalPrisoner"));
        assert!(p.contains("Learn more about Ivan Ivanov:\n"));
    }
}
