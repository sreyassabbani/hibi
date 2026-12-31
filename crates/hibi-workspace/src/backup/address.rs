//! The address of a repository as a person gives it: `you/notes`, a page's link, HTTPS, SSH or
//! a folder. Parsing only. Nothing is run and nothing is read.
//!
//! What it gives back never holds a password or token, and can't be read by Git as an option or
//! as a program to run.

use std::path::PathBuf;

use crate::settings::expand_home;

/// How Git reaches a repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    Ssh,
    Https,
    /// Plain `http`, which nothing converts to or from.
    Http,
    /// A folder on this Mac or a disk it has.
    Folder,
}

/// One way of writing the address for Git.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub url: String,
    pub transport: Transport,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    /// The ways to try, the preferred first.
    pub forms: Vec<Form>,
    /// For a person: `github.com/you/notes`, or the folder.
    pub name: String,
    /// The server, or `None` for a folder.
    pub host: Option<String>,
    /// The repository on that server, without `.git`.
    pub path: String,
    /// Where anyone could try to read it without signing in.
    pub web: Option<String>,
    /// A password or token was in what was given, and was left out.
    pub secret: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BadAddress {
    Empty,
    /// It would be read as an option or would run a program.
    Unsafe,
    /// A kind of address Hibi doesn't back up to.
    Unsupported,
    /// It doesn't name a repository.
    NotARepository,
    /// A folder has to be given from the top or from home.
    NotWhole,
}

impl Address {
    /// Whether `url` names the same repository, however it is written.
    pub fn is(&self, url: &str) -> bool {
        let Ok(other) = parse(url) else {
            return false;
        };
        match (&self.host, &other.host) {
            (Some(host), Some(their)) => {
                host.eq_ignore_ascii_case(their) && self.path.eq_ignore_ascii_case(&other.path)
            }
            (None, None) => canonical(&self.path) == canonical(&other.path),
            _ => false,
        }
    }
}

fn canonical(path: &str) -> PathBuf {
    let path = expand_home(path);
    path.canonicalize().unwrap_or(path)
}

/// `url` without the name and password it may carry, for showing and logging.
pub fn redacted(url: &str) -> String {
    let mut out = String::new();
    let mut rest = url;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c == '/' || c.is_whitespace() || c == '\'' || c == '"')
            .unwrap_or(tail.len());
        let authority = &tail[..end];
        let ssh = head.ends_with("ssh://");
        match authority.rsplit_once('@') {
            // An SSH user such as `git` is no secret.
            Some((user, host)) if ssh => {
                out.push_str(user.split(':').next().unwrap_or_default());
                out.push('@');
                out.push_str(host);
            }
            Some((_, host)) => out.push_str(host),
            None => out.push_str(authority),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// What was typed, without the command someone copied it with.
fn bare(input: &str) -> &str {
    let mut text = input.trim();
    for command in ["git clone ", "gh repo clone ", "git remote add origin "] {
        if let Some(rest) = text.strip_prefix(command) {
            text = rest.trim();
        }
    }
    let pairs = [('"', '"'), ('\'', '\''), ('<', '>')];
    for (open, close) in pairs {
        if let Some(inner) = text.strip_prefix(open).and_then(|t| t.strip_suffix(close)) {
            text = inner.trim();
        }
    }
    text
}

pub fn parse(input: &str) -> Result<Address, BadAddress> {
    let text = bare(input);
    if text.is_empty() {
        return Err(BadAddress::Empty);
    }
    // `ext::sh -c …` and other helpers run programs; a leading dash is an option.
    let helper = text.split_once("::").is_some_and(|(before, _)| {
        !before.is_empty()
            && before
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-._".contains(c))
    });
    if text.starts_with('-') || helper || text.chars().any(char::is_control) {
        return Err(BadAddress::Unsafe);
    }
    if ["/", "~/", "./", "../"].iter().any(|p| text.starts_with(p)) || text == "~" {
        return folder(text);
    }
    if let Some(path) = text.strip_prefix("file://") {
        return match path.starts_with('/') {
            true => folder(path),
            false => Err(BadAddress::Unsupported),
        };
    }
    if text.chars().any(char::is_whitespace) {
        return Err(BadAddress::NotARepository);
    }
    if let Some((scheme, rest)) = text.split_once("://") {
        let scheme = scheme.to_ascii_lowercase();
        return match scheme.as_str() {
            "https" | "http" => web(&scheme, rest),
            "ssh" | "git+ssh" | "ssh+git" => ssh_url(rest),
            _ => Err(BadAddress::Unsupported),
        };
    }
    let first = text.split('/').next().unwrap_or_default();
    if let Some(at) = first.rfind('@') {
        let (user, rest) = (&text[..at], &text[at + 1..]);
        let secret = user.contains(':');
        let user = user.split(':').next().unwrap_or_default();
        return match rest.split('/').next().unwrap_or_default().split_once(':') {
            Some(_) => {
                let (host, path) = rest.split_once(':').ok_or(BadAddress::NotARepository)?;
                ssh(Some(user), host, None, path, secret)
            }
            // `token@github.com/you/notes`: a web address without its scheme.
            None => web("https", text),
        };
    }
    if let Some((host, path)) = text.split_once(':')
        && !host.contains('/')
    {
        return ssh(None, host, None, path, false);
    }
    if first.contains('.') {
        return web("https", text);
    }
    match text.trim_end_matches('/').split('/').collect::<Vec<_>>()[..] {
        [owner, name] if name_like(owner) && name_like(name) => {
            github(&format!("{owner}/{name}"), false)
        }
        _ => Err(BadAddress::NotARepository),
    }
}

fn name_like(part: &str) -> bool {
    !part.is_empty()
        && !part.starts_with('-')
        && part != "."
        && part != ".."
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

fn folder(text: &str) -> Result<Address, BadAddress> {
    if text.starts_with('.') || text == "~" {
        return Err(BadAddress::NotWhole);
    }
    let path = expand_home(text).to_string_lossy().into_owned();
    if !path.starts_with('/') {
        return Err(BadAddress::NotWhole);
    }
    let path = match path.trim_end_matches('/') {
        "" => return Err(BadAddress::NotARepository),
        path => path.to_owned(),
    };
    Ok(Address {
        forms: vec![Form {
            url: path.clone(),
            transport: Transport::Folder,
        }],
        name: path.clone(),
        host: None,
        path,
        web: None,
        secret: false,
    })
}

/// `owner/name` on GitHub.
fn github(path: &str, secret: bool) -> Result<Address, BadAddress> {
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let (Some(owner), Some(name)) = (parts.next(), parts.next()) else {
        return Err(BadAddress::NotARepository);
    };
    let name = name.strip_suffix(".git").unwrap_or(name);
    if !name_like(owner) || !name_like(name) {
        return Err(BadAddress::NotARepository);
    }
    let path = format!("{owner}/{name}");
    let https = format!("https://github.com/{path}.git");
    Ok(Address {
        forms: vec![
            Form {
                url: format!("git@github.com:{path}.git"),
                transport: Transport::Ssh,
            },
            Form {
                url: https.clone(),
                transport: Transport::Https,
            },
        ],
        name: format!("github.com/{path}"),
        host: Some("github.com".to_owned()),
        path,
        web: Some(https),
        secret,
    })
}

/// The server and port of `[::1]:22` or `host:22`.
fn server(authority: &str) -> Result<(&str, Option<&str>), BadAddress> {
    let (host, port) = if authority.starts_with('[') {
        let end = authority.find(']').ok_or(BadAddress::NotARepository)?;
        let port = authority[end + 1..].strip_prefix(':');
        (&authority[..=end], port)
    } else {
        match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let port = port.filter(|port| !port.is_empty());
    if port.is_some_and(|port| port.parse::<u16>().is_err()) {
        return Err(BadAddress::NotARepository);
    }
    // SSH reads a server that starts with a dash as an option.
    if host.starts_with('-') {
        return Err(BadAddress::Unsafe);
    }
    let fine = |c: char| c.is_ascii_alphanumeric() || "-_.[]:".contains(c) || !c.is_ascii();
    if host.is_empty() || !host.chars().all(fine) {
        return Err(BadAddress::NotARepository);
    }
    Ok((host, port))
}

/// The repository's part of a page's path: forges put their pages under it.
fn repository<'a>(host: &str, path: &'a str) -> &'a str {
    let mut path = path.trim_matches('/');
    for page in ["/-/", "/src/branch/", "/src/commit/"] {
        if let Some(at) = path.find(page) {
            path = &path[..at];
        }
    }
    if host == "bitbucket.org" || host == "codeberg.org" {
        let end = path
            .match_indices('/')
            .nth(1)
            .map_or(path.len(), |(at, _)| at);
        path = &path[..end];
    }
    path
}

/// An `http` or `https` address: what comes after the scheme.
fn web(scheme: &str, rest: &str) -> Result<Address, BadAddress> {
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    // A token in the query goes with the query.
    let query = rest[end..].contains("token");
    let rest = &rest[..end];
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (authority, userinfo) = match authority.rsplit_once('@') {
        Some((user, server)) => (server, !user.is_empty()),
        None => (authority, false),
    };
    let secret = userinfo || query;
    let (host, port) = server(authority)?;
    let mut host = host.to_ascii_lowercase();
    if host == "www.github.com" {
        host = "github.com".to_owned();
    }
    if scheme == "https" && port.is_none() && host == "github.com" {
        return github(path, secret);
    }
    let typed = repository(&host, path);
    let path = typed.strip_suffix(".git").unwrap_or(typed);
    if path.is_empty() || path.starts_with('-') {
        return Err(BadAddress::NotARepository);
    }
    let port = port.map_or_else(String::new, |port| format!(":{port}"));
    let url = format!("{scheme}://{host}{port}/{typed}");
    let https = scheme == "https";
    let mut forms = vec![Form {
        url: url.clone(),
        transport: if https {
            Transport::Https
        } else {
            Transport::Http
        },
    }];
    // A server on another port says nothing about where its SSH is.
    if https && port.is_empty() && host.contains('.') {
        forms.insert(
            0,
            Form {
                url: format!("git@{host}:{path}.git"),
                transport: Transport::Ssh,
            },
        );
    }
    Ok(Address {
        forms,
        name: format!("{host}{port}/{path}"),
        host: Some(host),
        path: path.to_owned(),
        web: Some(url),
        secret,
    })
}

/// `ssh://` and what comes after it.
fn ssh_url(rest: &str) -> Result<Address, BadAddress> {
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (user, authority, secret) = match authority.rsplit_once('@') {
        Some((user, server)) => {
            let secret = user.contains(':');
            (user.split(':').next(), server, secret)
        }
        None => (None, authority, false),
    };
    let (host, port) = server(authority)?;
    ssh(user, host, Some(port), path, secret)
}

/// `url_port` is `None` for the short form, `user@host:path`.
fn ssh(
    user: Option<&str>,
    host: &str,
    url_port: Option<Option<&str>>,
    path: &str,
    secret: bool,
) -> Result<Address, BadAddress> {
    let (host, _) = server(host)?;
    let user = user.filter(|user| !user.is_empty());
    let odd = |c: char| !(c.is_ascii_alphanumeric() || "-_.+".contains(c));
    if user.is_some_and(|user| user.starts_with('-') || user.contains(odd)) {
        return Err(BadAddress::Unsafe);
    }
    let trimmed = path.trim_end_matches('/');
    let bare = trimmed.trim_start_matches('/');
    let bare = bare.strip_suffix(".git").unwrap_or(bare);
    if bare.is_empty() {
        return Err(BadAddress::NotARepository);
    }
    if trimmed.starts_with('-') || bare.starts_with('-') {
        return Err(BadAddress::Unsafe);
    }
    let at = user.map_or_else(String::new, |user| format!("{user}@"));
    let port = url_port.flatten();
    let url = match url_port {
        None => format!("{at}{host}:{trimmed}"),
        Some(port) => {
            let port = port.map_or_else(String::new, |port| format!(":{port}"));
            format!("ssh://{at}{host}{port}/{bare}{}", suffix(trimmed))
        }
    };
    let lower = host.to_ascii_lowercase();
    let mut forms = vec![Form {
        url,
        transport: Transport::Ssh,
    }];
    // Only the shared `git` user of a forge says there is a web side.
    let forge = user == Some("git")
        && port.is_none_or(|port| port == "22")
        && lower.contains('.')
        && !trimmed.starts_with(['/', '~']);
    let web = forge.then(|| format!("https://{lower}/{bare}.git"));
    if let Some(web) = &web {
        forms.push(Form {
            url: web.clone(),
            transport: Transport::Https,
        });
    }
    Ok(Address {
        forms,
        name: format!("{lower}/{bare}"),
        host: Some(lower),
        path: bare.to_owned(),
        web,
        secret,
    })
}

fn suffix(path: &str) -> &'static str {
    if path.ends_with(".git") { ".git" } else { "" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(input: &str) -> Vec<String> {
        let address = parse(input).unwrap_or_else(|why| panic!("{input}: {why:?}"));
        address.forms.into_iter().map(|form| form.url).collect()
    }

    #[test]
    fn every_way_of_naming_a_github_repository_gives_the_same_two() {
        let both = [
            "git@github.com:you/notes.git",
            "https://github.com/you/notes.git",
        ];
        for input in [
            "you/notes",
            "you/notes/",
            "github.com/you/notes",
            "www.github.com/you/notes",
            "https://github.com/you/notes",
            "https://github.com/you/notes.git",
            "https://github.com/you/notes/",
            "https://github.com/you/notes/tree/main/2026",
            "https://github.com/you/notes?tab=readme-ov-file#top",
            "  <https://github.com/you/notes>  ",
            "git clone https://github.com/you/notes.git",
            "gh repo clone you/notes",
        ] {
            assert_eq!(urls(input), both, "{input}");
        }
        for input in [
            "git@github.com:you/notes.git",
            "git@github.com:you/notes",
            "ssh://git@github.com/you/notes.git",
        ] {
            let address = parse(input).unwrap();
            assert_eq!(address.forms[0].url, input, "{input}");
            assert_eq!(address.forms[1].url, both[1], "{input}");
            assert_eq!(address.name, "github.com/you/notes");
        }
    }

    #[test]
    fn other_hosts_keep_their_paths() {
        assert_eq!(
            urls("https://gitlab.com/group/sub/notes/-/tree/main?ref=x"),
            [
                "git@gitlab.com:group/sub/notes.git",
                "https://gitlab.com/group/sub/notes"
            ]
        );
        assert_eq!(
            urls("https://codeberg.org/you/notes/src/branch/main/a.md"),
            [
                "git@codeberg.org:you/notes.git",
                "https://codeberg.org/you/notes"
            ]
        );
        assert_eq!(
            urls("https://git.example.com:8443/notes.git"),
            ["https://git.example.com:8443/notes.git"]
        );
        // A server of one's own: its user, port and paths say nothing about the web.
        for only in [
            "alice@server:repos/notes",
            "nas:/volume1/notes.git",
            "ssh://git@example.com:2222/you/notes",
            "github-work:you/notes",
        ] {
            assert_eq!(urls(only), [only], "{only}");
        }
        assert_eq!(urls("http://box/notes"), ["http://box/notes"]);
    }

    #[test]
    fn passwords_and_tokens_are_left_out() {
        for input in [
            "https://you:hunter2@github.com/you/notes",
            "https://ghp_abc123@github.com/you/notes.git",
            "https://x-access-token:ghs_abc@github.com/you/notes",
            "ghp_abc123@github.com/you/notes",
            "https://github.com/you/notes?token=ghp_abc123",
        ] {
            let address = parse(input).unwrap();
            assert!(address.secret, "{input}");
            let said = format!("{address:?}");
            for secret in ["hunter2", "ghp_abc123", "ghs_abc"] {
                assert!(!said.contains(secret), "{said}");
            }
        }
        let ssh = parse("ssh://git:hunter2@example.com/notes").unwrap();
        assert!(ssh.secret && !format!("{ssh:?}").contains("hunter2"));
        let short = parse("git:hunter2@example.com:you/notes").unwrap();
        assert!(short.secret && !format!("{short:?}").contains("hunter2"));
        assert!(!parse("git@github.com:you/notes").unwrap().secret);
        assert_eq!(
            redacted("fatal: 'https://a:b@host/x' and ssh://git:pw@host/y"),
            "fatal: 'https://host/x' and ssh://git@host/y"
        );
    }

    #[test]
    fn what_could_run_something_is_refused() {
        for input in [
            "-oProxyCommand=sh",
            "--upload-pack=x",
            "ext::sh -c id",
            "fd::17",
            "file::/tmp/x",
            "ssh://-oProxyCommand=id/x",
            "git@-oProxyCommand=id:x",
            "-oProxyCommand=id:x",
            "-x@host:path",
            "host:-x",
            "a\nb",
        ] {
            assert_eq!(parse(input), Err(BadAddress::Unsafe), "{input:?}");
        }
        for input in ["git://github.com/you/notes", "ftp://x/y", "file://host/x"] {
            assert_eq!(parse(input), Err(BadAddress::Unsupported), "{input}");
        }
        for input in [
            "notes",
            "a/b/c",
            "https://github.com/you",
            "hello there",
            "host:",
        ] {
            assert_eq!(parse(input), Err(BadAddress::NotARepository), "{input}");
        }
        assert_eq!(parse(" "), Err(BadAddress::Empty));
        assert_eq!(parse("./notes"), Err(BadAddress::NotWhole));
    }

    #[test]
    fn folders_and_sameness() {
        assert_eq!(
            urls("/Volumes/Disk/notes.git/"),
            ["/Volumes/Disk/notes.git"]
        );
        assert_eq!(urls("file:///tmp/a b"), ["/tmp/a b"]);
        let notes = parse("you/notes").unwrap();
        assert!(notes.is("https://github.com/You/Notes.git"));
        assert!(notes.is("git@github.com:you/notes"));
        assert!(!notes.is("you/other"));
        assert!(!notes.is("git@gitlab.com:you/notes"));
        assert!(!notes.is("/you/notes"));
    }
}
