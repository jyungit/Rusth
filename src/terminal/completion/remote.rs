use super::{offer, paths, Candidate, Terminal, MAX_CANDIDATES};
use crate::service::{DirectoryMatches, Lookup, Suggestions};
use rusth_core::ssh::NameQuery;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Remote {
    pub pending: Option<(Uuid, String)>,
    pub manual: bool,
    names: Option<(NameQuery, Vec<String>, Instant)>,
    directory: Option<(DirectoryMatches, Instant)>,
}

fn names<'a>(prefix: &'a str, cwd: &str) -> Option<(NameQuery, &'a str)> {
    let (context, fragment) = prefix.rsplit_once(' ')?;
    if fragment.starts_with('-')
        || fragment
            .chars()
            .any(|c| !c.is_alphanumeric() && !"-_./+@".contains(c))
    {
        return None;
    }
    let query = match context.trim_end() {
        "git switch" | "git checkout" | "git merge" | "git rebase" | "git diff" | "git log"
            if cwd.starts_with('/') =>
        {
            NameQuery::GitBranches(cwd.into())
        }
        "docker logs"
        | "docker logs -f"
        | "docker logs --follow"
        | "docker start"
        | "docker inspect" => NameQuery::Containers { running: false },
        "docker stop" | "docker restart" | "docker exec" | "docker exec -it" | "docker stats" => {
            NameQuery::Containers { running: true }
        }
        _ => {
            let context = context.strip_prefix("sudo ").unwrap_or(context);
            let service = context.strip_prefix("systemctl ")?;
            let verb = service.strip_prefix("--user ").unwrap_or(service);
            if !matches!(
                verb.trim_end(),
                "status"
                    | "restart"
                    | "reload"
                    | "start"
                    | "stop"
                    | "enable"
                    | "disable"
                    | "is-active"
                    | "is-enabled"
                    | "show"
                    | "cat"
            ) {
                return None;
            }
            NameQuery::Services {
                user: service.starts_with("--user "),
            }
        }
    };
    Some((query, fragment))
}

impl Remote {
    pub(super) fn directory(&self) -> Option<&DirectoryMatches> {
        let (matches, time) = self.directory.as_ref()?;
        (time.elapsed() <= Duration::from_secs(45)).then_some(matches)
    }

    pub(super) fn forget_directory(&mut self) {
        self.directory = None;
    }

    pub(super) fn suggest(&self, prefix: &str, cwd: &str, items: &mut Vec<Candidate>) {
        let Some((query, results, time)) = &self.names else {
            return;
        };
        let Some((wanted, fragment)) = names(prefix, cwd) else {
            return;
        };
        if &wanted != query || time.elapsed() > Duration::from_secs(45) {
            return;
        }
        let label = match query {
            NameQuery::GitBranches(_) => "分支",
            NameQuery::Containers { .. } => "容器",
            NameQuery::Services { .. } => "服务",
        };
        for name in results {
            if let Some(rest) = name.strip_prefix(fragment) {
                offer(items, prefix, format!("{prefix}{rest}"), label);
                if items.len() == MAX_CANDIDATES {
                    break;
                }
            }
        }
    }
}

impl Terminal {
    pub fn prediction_lookup(&self, cwd: &str, home: &str) -> Option<(String, Lookup)> {
        if self.prediction.querying() {
            return None;
        }
        let prefix = self.confirmed_prefix()?;
        let query = if let Some((query, _)) = names(&prefix, cwd) {
            Lookup::Names(query)
        } else {
            paths::lookup(&prefix, cwd, home)?
        };
        Some((prefix, query))
    }

    pub fn request_prediction(&mut self, cwd: &str, home: &str) -> Option<(Uuid, Lookup)> {
        let (prefix, query) = self.prediction_lookup(cwd, home)?;
        let token = Uuid::new_v4();
        self.prediction.dismissed = false;
        self.prediction.remote.pending = Some((token, prefix));
        Some((token, query))
    }

    // Any new key, popup, focus change or tab switch invalidates the request.
    pub fn receive_prediction(&mut self, token: Uuid, result: Option<Suggestions>) -> bool {
        let Some((_, prefix)) = self
            .prediction
            .remote
            .pending
            .take_if(|(id, _)| *id == token)
        else {
            return false;
        };
        if self.confirmed_prefix().as_ref() != Some(&prefix) {
            return false;
        }
        match result {
            None => return true,
            Some(Suggestions::Names(query, names)) => {
                self.prediction.remote.names = Some((query, names, Instant::now()));
            }
            Some(Suggestions::Directory(files)) => {
                self.prediction.remote.directory = Some((files, Instant::now()));
            }
        }
        self.prediction.prefix.clear();
        self.prediction.remote.manual = true;
        true
    }
}
