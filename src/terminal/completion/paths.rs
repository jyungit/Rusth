use super::{offer, safe_text, Candidate, Sources, MAX_CANDIDATES};
use crate::{
    service::{DirectoryMatches, Lookup},
    shell_word::word,
};
use rusth_core::{sftp, RemoteEntryKind};

fn escape(name: &str, quote: Option<char>) -> Option<String> {
    let mut text = String::new();
    for c in name.chars() {
        match quote {
            Some('\'') if c == '\'' => {
                text.push_str("'\\''");
                continue;
            }
            Some('"') if c == '!' => return None, // interactive history expansion
            Some('"') if matches!(c, '"' | '$' | '\\' | '\u{60}') => text.push('\\'),
            None if !c.is_alphanumeric() && !"-._/+:,@%".contains(c) => text.push('\\'),
            _ => (),
        }
        text.push(c);
    }
    if let Some(c) = quote {
        text.push(c);
    }
    Some(text)
}

fn directory(base: &str, path: &str) -> Option<String> {
    let mut dir = if path.starts_with('/') {
        "/".to_owned()
    } else if base.starts_with('/') {
        base.to_owned()
    } else {
        return None;
    };
    for part in path.split('/') {
        match part {
            "" | "." => (),
            ".." if dir == "/" => (),
            ".." => dir = sftp::remote_parent(&dir),
            _ => dir = sftp::remote_join(&dir, part),
        }
    }
    Some(dir)
}

struct Request {
    dir: String,
    fragment: String,
    quote: Option<char>,
    dirs_only: bool,
}

fn request(prefix: &str, cwd: &str, home: &str) -> Option<Request> {
    let line = prefix.strip_prefix("sudo ").unwrap_or(prefix);
    let (cmd, args) = line.split_once(' ')?;
    let dirs_only = matches!(cmd, "cd" | "pushd" | "rmdir");
    let path = word(args)?;
    if !dirs_only
        && !matches!(
            cmd,
            "ls" | "cat"
                | "head"
                | "tail"
                | "less"
                | "more"
                | "file"
                | "stat"
                | "du"
                | "cp"
                | "mv"
                | "vim"
                | "vi"
                | "nano"
                | "nvim"
                | "source"
                | "bash"
                | "sh"
                | "python"
                | "python3"
                | "node"
                | "tar"
                | "zip"
                | "unzip"
                | "realpath"
        )
        && !["./", "../", "/", "~/"]
            .iter()
            .any(|p| path.value.starts_with(p))
    {
        return None;
    }
    let (base, value) = if path.tilde {
        let rest = path.value.strip_prefix("~/")?;
        (home, rest)
    } else {
        (cwd, path.value.as_str())
    };
    let split = value.rfind('/').map_or(0, |i| i + 1);
    let (parent, fragment) = value.split_at(split);
    Some(Request {
        dir: directory(base, parent)?,
        fragment: fragment.into(),
        quote: path.quote,
        dirs_only,
    })
}

pub(super) fn lookup(prefix: &str, cwd: &str, home: &str) -> Option<Lookup> {
    let path = request(prefix, cwd, home)?;
    Some(Lookup::Directory {
        path: path.dir,
        fragment: path.fragment,
    })
}

pub(super) fn suggest(
    prefix: &str,
    sources: &Sources<'_>,
    remote: Option<&DirectoryMatches>,
    items: &mut Vec<Candidate>,
) {
    if items.len() >= MAX_CANDIDATES {
        return;
    }
    let Some(path) = request(prefix, sources.cwd, sources.home) else {
        return;
    };
    let fragment = path.fragment.as_str();
    let add = |name: &str, folder: bool, items: &mut Vec<Candidate>| {
        if (path.dirs_only && !folder)
            || !name.starts_with(fragment)
            || name.starts_with('-')
            || (name.starts_with('.') && !fragment.starts_with('.'))
            || matches!(name, "." | "..")
            || name.contains('/')
            || !safe_text(name)
        {
            return;
        }
        let rest = &name[fragment.len()..];
        let Some(suffix) = escape(
            &format!("{rest}{}", if folder { "/" } else { "" }),
            path.quote,
        ) else {
            return;
        };
        offer(
            items,
            prefix,
            format!("{prefix}{suffix}"),
            if folder { "目录" } else { "文件" },
        );
    };
    if let Some(files) = remote.filter(|m| {
        m.path == path.dir
            && fragment.starts_with(&m.fragment)
            && fragment.starts_with('.') == m.fragment.starts_with('.')
    }) {
        for (name, folder) in &files.entries {
            add(name, *folder, items);
            if items.len() == MAX_CANDIDATES {
                break;
            }
        }
    } else if let Some(files) = (sources.cached)(&path.dir) {
        for file in files.iter() {
            add(&file.name, file.kind == RemoteEntryKind::Directory, items);
            if items.len() == MAX_CANDIDATES {
                break;
            }
        }
    }
}
