//! Objects in a bucket of any storage that speaks S3: Amazon's own, Cloudflare R2, Backblaze B2, MinIO and others.
//!
//! It is told what to do by the variables the other tools use: `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`,
//! `AWS_SESSION_TOKEN`, `AWS_REGION`, and `AWS_ENDPOINT_URL` for any storage but Amazon's.

use std::fmt::Write as _;
use std::io::Read as _;
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use anyhow::{Context as _, Result, bail, ensure};
use hmac::{Hmac, Mac as _};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

/// How often something is tried before it counts as failed: storage is allowed to be busy for a moment.
const TRIES: u32 = 6;
/// More than the largest object there is.
const MOST: u64 = 2 << 30;

pub struct Bucket {
    agent: ureq::Agent,
    /// The scheme and the host, with no path.
    endpoint: String,
    /// `/bucket`, which begins every path.
    path: String,
    /// What the names of all objects begin with: empty, or ending in `/`.
    prefix: String,
    region: String,
    who: Who,
}

struct Who {
    id: String,
    secret: Zeroizing<String>,
    token: Option<String>,
}

enum Answer {
    Good(Vec<u8>),
    Missing,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn signed(key: &[u8], text: &str) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("a key of any length");
    mac.update(text.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

/// As S3 wants names in an address: everything but these characters as `%XX`.
fn escaped(text: &str, slash: bool) -> String {
    text.bytes().fold(String::new(), |mut out, byte| {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) || (slash && byte == b'/') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
        out
    })
}

/// A time as `20130524T000000Z`.
pub fn stamp(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // The calendar in years that begin in March, so that the leap day is the last.
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    format!("{year:04}{month:02}{date:02}T{:02}{:02}{:02}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

/// The `Authorization` of a request. `headers` are all that are signed, in the order of their names.
fn authorization(
    who: &Who,
    region: &str,
    method: &str,
    path: &str,
    query: &str,
    headers: &[(&str, &str)],
    payload: &str,
    at: &str,
) -> String {
    let lines: String = headers.iter().map(|(name, value)| format!("{name}:{value}\n")).collect();
    let names = headers.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(";");
    let request = format!("{method}\n{path}\n{query}\n{lines}\n{names}\n{payload}");
    let day = &at[..8];
    let scope = format!("{day}/{region}/s3/aws4_request");
    let text = format!("AWS4-HMAC-SHA256\n{at}\n{scope}\n{}", hex(&Sha256::digest(request)));
    let first = Zeroizing::new(format!("AWS4{}", *who.secret));
    let key = [region, "s3", "aws4_request"].iter().fold(signed(first.as_bytes(), day), |key, part| signed(&key, part));
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope},SignedHeaders={names},Signature={}",
        who.id,
        hex(&signed(&key, &text))
    )
}

/// What stands between `<name>` and `</name>`, and what follows.
fn within<'a>(text: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let (_, rest) = text.split_once(&format!("<{name}>"))?;
    rest.split_once(&format!("</{name}>"))
}

/// The objects of one page of a list, and where the next page begins.
fn page(text: &str) -> Result<(Vec<(String, u64)>, Option<String>)> {
    let (mut found, mut rest) = (Vec::new(), text);
    while let Some((one, after)) = within(rest, "Contents") {
        let key = within(one, "Key").context("an object without a name in the bucket's list")?.0;
        let size = within(one, "Size").context("an object without a size in the bucket's list")?.0.parse()?;
        found.push((key.to_owned(), size));
        rest = after;
    }
    let more = within(text, "IsTruncated").is_some_and(|(it, _)| it == "true");
    let next = within(text, "NextContinuationToken").map(|(it, _)| it.replace("&amp;", "&"));
    ensure!(!more || next.is_some(), "the bucket's list goes on and does not say where");
    Ok((found, next.filter(|_| more)))
}

/// The bucket and the folder in it that `s3://bucket/folder` names; none when it is no such address.
///
/// # Errors
///
/// When it begins like one and is none.
pub fn address(text: &str) -> Result<Option<(String, String)>> {
    let Some(rest) = text.strip_prefix("s3://") else { return Ok(None) };
    let (bucket, folder) = rest.split_once('/').unwrap_or((rest, ""));
    let folder = folder.trim_matches('/');
    let sound = |text: &str, also: &[u8]| text.bytes().all(|byte| byte.is_ascii_alphanumeric() || also.contains(&byte));
    ensure!(!bucket.is_empty() && sound(bucket, b"-._"), "{text} names no bucket: it is written s3://bucket/folder");
    ensure!(sound(folder, b"-._/"), "the folder in {text} may have letters, digits, and - . _ /");
    let prefix = if folder.is_empty() { String::new() } else { format!("{folder}/") };
    Ok(Some((bucket.to_owned(), prefix)))
}

impl Bucket {
    /// # Errors
    ///
    /// When the variables that say who asks are not set.
    pub fn open(bucket: &str, prefix: String) -> Result<Self> {
        let said = |name: &str| std::env::var(name).ok().filter(|it| !it.is_empty());
        let needed =
            |name: &str| said(name).with_context(|| format!("{name} is not set: a store in a bucket needs it"));
        let region = said("AWS_REGION").or_else(|| said("AWS_DEFAULT_REGION"));
        let endpoint = said("AWS_ENDPOINT_URL_S3").or_else(|| said("AWS_ENDPOINT_URL"));
        let region = region.unwrap_or_else(|| if endpoint.is_some() { "auto" } else { "us-east-1" }.to_owned());
        let endpoint = endpoint.unwrap_or_else(|| format!("https://s3.{region}.amazonaws.com"));
        let endpoint = endpoint.trim_end_matches('/').to_owned();
        let host = endpoint.strip_prefix("https://").or_else(|| endpoint.strip_prefix("http://"));
        ensure!(
            host.is_some_and(|host| !host.is_empty() && !host.contains('/')),
            "AWS_ENDPOINT_URL is no address such as https://host"
        );
        let who = Who {
            id: needed("AWS_ACCESS_KEY_ID")?,
            secret: Zeroizing::new(needed("AWS_SECRET_ACCESS_KEY")?),
            token: said("AWS_SESSION_TOKEN"),
        };
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .max_idle_connections_per_host(64)
            .max_idle_connections(64)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .into();
        Ok(Self { agent, endpoint, path: format!("/{bucket}"), prefix, region, who })
    }

    fn once(&self, method: &str, path: &str, query: &str, body: &[u8]) -> Result<(u16, Vec<u8>)> {
        let at = stamp(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?.as_secs());
        let payload = hex(&Sha256::digest(body));
        let host = self.endpoint.split_once("://").context("no host")?.1;
        let mut headers = vec![("host", host), ("x-amz-content-sha256", &payload), ("x-amz-date", &at)];
        if let Some(token) = &self.who.token {
            headers.push(("x-amz-security-token", token));
        }
        let allowed = authorization(&self.who, &self.region, method, path, query, &headers, &payload, &at);
        let mark = if query.is_empty() { "" } else { "?" };
        let mut request =
            ureq::http::Request::builder().method(method).uri(format!("{}{path}{mark}{query}", self.endpoint));
        for (name, value) in &headers[1..] {
            request = request.header(*name, *value);
        }
        let request = request.header("authorization", allowed);
        let answer = match method {
            "PUT" => self.agent.run(request.body(body)?)?,
            _ => self.agent.run(request.body(())?)?,
        };
        let status = answer.status().as_u16();
        let mut said = Vec::new();
        answer.into_body().into_reader().take(MOST).read_to_end(&mut said)?;
        Ok((status, said))
    }

    fn ask(&self, method: &str, name: &str, query: &str, body: &[u8]) -> Result<Answer> {
        let path = if name.is_empty() {
            self.path.clone()
        } else {
            format!("{}/{}{}", self.path, escaped(&self.prefix, true), escaped(name, true))
        };
        let mut tried = 0;
        loop {
            crate::go_on()?;
            tried += 1;
            let why = match self.once(method, &path, query, body) {
                Ok((200..=299, said)) => return Ok(Answer::Good(said)),
                Ok((404, said)) if !name.is_empty() && !String::from_utf8_lossy(&said).contains("NoSuchBucket") => {
                    return Ok(Answer::Missing);
                }
                Ok((status, said)) => {
                    let said = String::from_utf8_lossy(&said);
                    let word = |name| within(&said, name).map(|(it, _)| it).unwrap_or_default();
                    let why = format!("the storage answered {status} {} {}", word("Code"), word("Message"));
                    let passes = status >= 500 || status == 429 || status == 408 || word("Code") == "RequestTimeout";
                    ensure!(passes, "{}", why.trim_end());
                    anyhow::anyhow!(why)
                }
                Err(error) => error,
            };
            if tried == TRIES {
                return Err(why.context(format!("the storage could not be reached, tried {TRIES} times")));
            }
            sleep(Duration::from_millis(100 << tried));
        }
    }

    /// An object; none when it is not there.
    ///
    /// # Errors
    ///
    /// When the storage does not answer, or refuses.
    pub fn get(&self, name: &str) -> Result<Option<Vec<u8>>> {
        Ok(match self.ask("GET", name, "", &[])? {
            Answer::Good(bytes) => Some(bytes),
            Answer::Missing => None,
        })
    }

    /// Writes an object. It is there whole or not at all.
    ///
    /// # Errors
    ///
    /// When the storage did not take it.
    pub fn put(&self, name: &str, bytes: &[u8]) -> Result<()> {
        match self.ask("PUT", name, "", bytes)? {
            Answer::Good(_) => Ok(()),
            Answer::Missing => bail!("the storage has no such place"),
        }
    }

    /// The names and sizes of all objects whose names begin like this, in order.
    ///
    /// # Errors
    ///
    /// When the storage does not answer, or refuses.
    pub fn list(&self, begins: &str) -> Result<Vec<(String, u64)>> {
        let (mut all, mut from) = (Vec::new(), None::<String>);
        loop {
            let next = from.map(|from| format!("continuation-token={}&", escaped(&from, false))).unwrap_or_default();
            let query = format!("{next}list-type=2&prefix={}", escaped(&format!("{}{begins}", self.prefix), false));
            let Answer::Good(said) = self.ask("GET", "", &query, &[])? else { bail!("there is no such bucket") };
            let (found, more) = page(std::str::from_utf8(&said).context("the bucket's list is damaged")?)?;
            for (name, size) in found {
                all.push((
                    name.strip_prefix(&self.prefix).context("the bucket lists what was not asked for")?.to_owned(),
                    size,
                ));
            }
            match more {
                None => return Ok(all),
                more => from = more,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_signed_as_amazon_shows_it() {
        // The example "GET Object" of Amazon's description of Signature Version 4.
        let who = Who {
            id: "AKIAIOSFODNN7EXAMPLE".into(),
            secret: Zeroizing::new("wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into()),
            token: None,
        };
        let nothing = hex(&Sha256::digest(b""));
        let headers = [
            ("host", "examplebucket.s3.amazonaws.com"),
            ("range", "bytes=0-9"),
            ("x-amz-content-sha256", nothing.as_str()),
            ("x-amz-date", "20130524T000000Z"),
        ];
        let said = authorization(&who, "us-east-1", "GET", "/test.txt", "", &headers, &nothing, "20130524T000000Z");
        assert!(said.ends_with("Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"), "{said}");
    }

    #[test]
    fn times_are_told_by_the_calendar() {
        for (seconds, told) in [
            (0, "19700101T000000Z"),
            (951_782_400, "20000229T000000Z"),
            (1_369_353_600, "20130524T000000Z"),
            (1_798_761_599, "20261231T235959Z"),
            (1_798_761_600, "20270101T000000Z"),
        ] {
            assert_eq!(stamp(seconds), told);
        }
    }

    #[test]
    fn addresses_are_read_or_refused() {
        let is = |text: &str| address(text).unwrap();
        assert_eq!(is("/mnt/backups"), None);
        assert_eq!(is("s3://boats"), Some(("boats".into(), String::new())));
        assert_eq!(is("s3://boats/a/b/"), Some(("boats".into(), "a/b/".into())));
        assert!(address("s3://").is_err() && address("s3:///a").is_err() && address("s3://boats/a b").is_err());
    }

    #[test]
    fn a_list_in_pages_is_read() {
        let text = "<R><IsTruncated>true</IsTruncated><Contents><Key>a/1</Key><Size>5</Size></Contents>\
                    <Contents><Key>a/2</Key><Size>70</Size></Contents><NextContinuationToken>x&amp;=</NextContinuationToken></R>";
        assert_eq!(page(text).unwrap(), (vec![("a/1".into(), 5), ("a/2".into(), 70)], Some("x&=".into())));
        assert_eq!(page("<R><IsTruncated>false</IsTruncated></R>").unwrap(), (vec![], None));
        assert!(page("<R><IsTruncated>true</IsTruncated></R>").is_err());
    }
}
