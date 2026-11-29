mod api;
mod input;
mod schedule;
mod store;
mod translit;

use std::io::{BufRead, Write};
use std::time::SystemTime;

fn prompt(stdin: &mut impl BufRead, msg: &str) -> Result<String, String> {
    print!("{msg}");
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let mut s = String::new();
    if stdin.read_line(&mut s).map_err(|e| e.to_string())? == 0 {
        return Err("unexpected end of input".into());
    }
    Ok(s.trim().to_string())
}

#[derive(PartialEq)]
enum Match {
    Post,
    Ask,
    All,
    No,
}

fn address_match(stdin: &mut impl BufRead, pct: Option<i64>) -> Result<Match, String> {
    let q = match pct {
        Some(p) => format!("Is this the address? (y=post/n/?=ask/a={p}%) "),
        None => "Is this the address? (y=post/n/?=ask) ".to_string(),
    };
    loop {
        match prompt(stdin, &q)?.to_lowercase().as_str() {
            "y" | "yes" => return Ok(Match::Post),
            "n" | "no" => return Ok(Match::No),
            "?" => return Ok(Match::Ask),
            "a" if pct.is_some() => return Ok(Match::All),
            _ => {}
        }
    }
}

fn login(stdin: &mut impl BufRead) -> Result<api::Client, String> {
    if let Some(c) = store::load_credentials()
        && let Some(token) = &c.access_token
    {
        let client = api::Client::new(&c.domain, Some(token.clone()));
        if client.verify().is_ok() {
            return Ok(client);
        }
        println!("Stored login is no longer valid.");
    }
    let domain = api::normalize_domain(&prompt(stdin, "Mastodon-compatible server domain: ")?);
    let client = api::Client::new(&domain, None);
    let mut creds = client.register(&domain)?;
    println!(
        "Open this link, log in and copy the auth code:\n\n{}\n",
        client.authorize_url(&creds)
    );
    let code = prompt(stdin, "Auth code: ")?;
    let token = client.exchange_code(&creds, &code)?;
    let client = api::Client::new(&domain, Some(token.clone()));
    client.verify()?;
    creds.access_token = Some(token);
    store::save_credentials(&creds)?;
    println!("Logged in.");
    Ok(client)
}

fn read_addresses(stdin: &mut impl BufRead) -> Result<Vec<String>, String> {
    loop {
        println!("Paste addresses, end with a single \".\" line:");
        let lines = input::read_block(stdin).map_err(|e| e.to_string())?;
        let a = input::parse_addresses(&lines);
        if !a.is_empty() {
            return Ok(a);
        }
        println!("No addresses found.");
    }
}

fn run() -> Result<(), String> {
    let mut stdin = std::io::stdin().lock();
    let client = login(&mut stdin)?;

    println!("Paste tab-separated rows, end with a single \".\" line:");
    let lines = input::read_block(&mut stdin).map_err(|e| e.to_string())?;
    let rows = input::parse_rows(&lines);
    if rows.is_empty() {
        return Err("no rows found".into());
    }
    let mut addresses = read_addresses(&mut stdin)?;
    let (mut last, scheduled) = client.queue()?;
    let x = schedule::interval_for(scheduled + rows.len());

    let mut auto: Option<i64> = None;
    for row in &rows {
        println!("\n=== {} ===", row.name);
        let (address, ask) = loop {
            let mut found = None;
            for i in input::rank_addresses(&row.name, &addresses) {
                println!("\n{}\n", addresses[i]);
                let pct = input::is_plain_name(&row.name)
                    .then(|| input::match_percent(&row.name, &addresses[i]));
                if let (Some(p), Some(t)) = (pct, auto)
                    && p >= t
                {
                    found = Some((i, false));
                    break;
                }
                match address_match(&mut stdin, pct)? {
                    Match::No => {}
                    m => {
                        if m == Match::All
                            && let Some(p) = pct
                        {
                            auto = Some(auto.map_or(p, |a| a.min(p)));
                        }
                        found = Some((i, m == Match::Ask));
                        break;
                    }
                }
            }
            match found {
                Some((i, ask)) => break (addresses.remove(i), ask),
                None => addresses = read_addresses(&mut stdin)?,
            }
        };
        let mut names: Option<(String, String)> = None;
        let compose = |names: &Option<(String, String)>| match names {
            Some((f, n)) => input::compose_post_with(row, &address, f, n),
            None => input::compose_post(row, &address),
        };
        let mut text = compose(&names);
        println!("\n{text}\n");
        let now = SystemTime::now();
        let at = schedule::next_time(now, last, x);
        let when = match at {
            Some(t) => {
                let dt = humantime::format_rfc3339_seconds(t);
                match last.and_then(|l| t.duration_since(l).ok()) {
                    Some(d) => format!("{dt} (+{})", humantime::format_duration(d)),
                    None => dt.to_string(),
                }
            }
            None => "now".to_string(),
        };
        if ask {
            let post = loop {
                match prompt(&mut stdin, &format!("Post this at {when}? (y/n/r=rename) "))?
                    .to_lowercase()
                    .as_str()
                {
                    "y" | "yes" => break true,
                    "n" | "no" => break false,
                    "r" => {
                        println!("\n{}", translit::transliterate(&row.name));
                        let (def_full, _) = input::default_names(row);
                        let full = prompt(&mut stdin, "Full name in post: ")?;
                        let full = if full.is_empty() { def_full } else { full };
                        let short = prompt(&mut stdin, "Short name in post: ")?;
                        let short = if short.is_empty() {
                            full.clone()
                        } else {
                            short
                        };
                        names = Some((full, short));
                        text = compose(&names);
                        println!("\n{text}\n");
                    }
                    _ => {}
                }
            };
            if !post {
                addresses.push(address);
                continue;
            }
        }
        if !ask {
            println!("Posting at {when}.");
        }
        client.post(&text, at)?;
        last = Some(at.unwrap_or(now));
        match at {
            Some(t) => println!("Scheduled for {}", humantime::format_rfc3339_seconds(t)),
            None => println!("Posted."),
        }
    }

    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}
