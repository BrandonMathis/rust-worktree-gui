use crate::git::{BranchRef, Checkout, Start};
use crate::{app::ProjectId, pull_request};
use iced::widget::combo_box;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectChoice {
    New,
    Existing,
}

impl std::fmt::Display for ProjectChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::New => "New Project…",
            Self::Existing => "Add Existing Repository…",
        })
    }
}

#[derive(Clone)]
pub enum Kind {
    Project,
    Worktree {
        project: ProjectId,
        anchor: Checkout,
        source: PathBuf,
    },
}

/// Where a new worktree's branch comes from (the form's **Start from** choice).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A new branch, from a base ref.
    NewBranch,
    /// A local or remote branch that already exists.
    Branch,
    /// An open pull request, listed by `gh`.
    PullRequest,
}

/// A dropdown's options, loaded in the background the first time its
/// [`Source`] is chosen.
#[derive(Clone, Debug, Default)]
pub enum Options<T> {
    #[default]
    NotLoaded,
    Loading,
    /// `combo_box::State` keeps the options and the search text typed so far.
    Loaded(combo_box::State<T>),
    Failed(String),
}

impl<T: std::fmt::Display + Clone> Options<T> {
    /// Starts loading unless the options are loaded or loading. A failed load
    /// is retried, so choosing the source again is how the user retries.
    fn load(&mut self) -> bool {
        if matches!(self, Self::NotLoaded | Self::Failed(_)) {
            *self = Self::Loading;
            return true;
        }
        false
    }

    /// Applies a background answer. One that arrives when nothing is loading
    /// (the form was closed and reopened meanwhile) is ignored.
    fn finish(&mut self, result: Result<Vec<T>, String>) {
        if matches!(self, Self::Loading) {
            *self = match result {
                Ok(options) => Self::Loaded(combo_box::State::new(options)),
                Err(error) => Self::Failed(error),
            };
        }
    }
}

#[derive(Clone)]
pub struct Draft {
    pub kind: Kind,
    pub parent: PathBuf,
    pub name: String,
    pub source: Source,
    /// For [`Source::NewBranch`]: the new branch's name and where it starts.
    pub branch: String,
    pub base: String,
    /// For [`Source::Branch`].
    pub branches: Options<BranchRef>,
    pub existing: Option<BranchRef>,
    /// For [`Source::PullRequest`].
    pub pull_requests: Options<pull_request::Open>,
    pub pull_request: Option<pull_request::Open>,
    /// For a worktree: open it with a managed agent instead of a terminal.
    pub managed: bool,
    pub submitting: bool,
}

/// An edit in the creation form. The form is a nested component, like
/// `settings::Draft`: the app forwards these to [`Draft::update`], which
/// handles the edits itself and reports an [`Outcome`] for the app to act on.
#[derive(Debug, Clone)]
pub enum Message {
    Name(String),
    Source(Source),
    Branch(String),
    Base(String),
    ChooseBranch(BranchRef),
    ChoosePullRequest(pull_request::Open),
    /// Choose between a terminal (`false`) and a managed agent (`true`).
    Managed(bool),
    Confirm,
    Cancel,
}

/// What the app must do after a [`Message`]: submitting and closing the form
/// need app state (the folder picker, Git, bookmarks), and the dropdowns' options
/// come from Git and `gh`, which run in the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Confirm,
    Cancel,
    ListBranches,
    ListPullRequests,
}

impl Draft {
    pub fn update(&mut self, message: Message) -> Option<Outcome> {
        match message {
            Message::Name(name) => self.name = name,
            Message::Source(source) => {
                self.source = source;
                match source {
                    Source::NewBranch => {}
                    Source::Branch if self.branches.load() => return Some(Outcome::ListBranches),
                    Source::PullRequest if self.pull_requests.load() => {
                        return Some(Outcome::ListPullRequests);
                    }
                    Source::Branch | Source::PullRequest => {}
                }
            }
            Message::Branch(branch) => self.branch = branch,
            Message::Base(base) => self.base = base,
            // A dropdown can't be disabled, so ignore picks once submitted.
            Message::ChooseBranch(branch) if !self.submitting => self.existing = Some(branch),
            Message::ChoosePullRequest(pr) if !self.submitting => self.pull_request = Some(pr),
            Message::ChooseBranch(_) | Message::ChoosePullRequest(_) => {}
            Message::Managed(managed) => self.managed = managed,
            Message::Confirm => return Some(Outcome::Confirm),
            Message::Cancel => return Some(Outcome::Cancel),
        }
        None
    }

    pub fn branches_listed(&mut self, result: Result<Vec<BranchRef>, String>) {
        self.branches.finish(result);
    }

    pub fn pull_requests_listed(&mut self, result: Result<Vec<pull_request::Open>, String>) {
        self.pull_requests.finish(result);
    }

    /// The project a worktree form belongs to.
    pub fn project(&self) -> Option<ProjectId> {
        match &self.kind {
            Kind::Worktree { project, .. } => Some(*project),
            Kind::Project => None,
        }
    }

    /// What the new worktree checks out, or what the user still has to fill in.
    pub fn start(&self) -> Result<Start, &'static str> {
        match self.source {
            Source::NewBranch if self.branch.trim().is_empty() => {
                Err("Enter a name for the new branch.")
            }
            Source::NewBranch => Ok(Start::NewBranch {
                branch: self.branch.trim().to_owned(),
                base: match self.base.trim() {
                    "" => "HEAD".to_owned(),
                    base => base.to_owned(),
                },
            }),
            Source::Branch => self
                .existing
                .clone()
                .map(Start::Branch)
                .ok_or("Choose a branch."),
            Source::PullRequest => self
                .pull_request
                .as_ref()
                .map(|pr| Start::PullRequest(pr.head.clone()))
                .ok_or("Choose a pull request."),
        }
    }

    /// The local branch the new worktree will be on, for the suggested folder name.
    fn chosen_branch(&self) -> String {
        match self.source {
            Source::NewBranch => self.branch.trim().to_owned(),
            Source::Branch => self
                .existing
                .as_ref()
                .map(|branch| branch.local_name().to_owned())
                .unwrap_or_default(),
            Source::PullRequest => self
                .pull_request
                .as_ref()
                .map(|pr| pr.head.local_branch())
                .unwrap_or_default(),
        }
    }

    pub fn new(kind: Kind, parent: PathBuf) -> Self {
        Self {
            kind,
            parent,
            name: String::new(),
            source: Source::NewBranch,
            branch: String::new(),
            base: "HEAD".into(),
            branches: Options::NotLoaded,
            existing: None,
            pull_requests: Options::NotLoaded,
            pull_request: None,
            managed: false,
            submitting: false,
        }
    }

    pub fn suggested_name(&self) -> String {
        let Kind::Worktree { anchor, .. } = &self.kind else {
            return String::new();
        };
        let branch: String = self
            .chosen_branch()
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let branch = branch.trim_matches(['-', '.']);
        if branch.is_empty() {
            return String::new();
        }
        let repo = anchor
            .root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("worktree");
        format!("{repo}-{branch}")
    }

    pub fn destination(&self) -> Result<PathBuf, &'static str> {
        if !self.parent.is_absolute() {
            return Err("Choose a location first.");
        }
        if matches!(self.kind, Kind::Worktree { .. }) {
            self.start()?;
        }
        let suggested = self.suggested_name();
        let name = if self.name.trim().is_empty() {
            &suggested
        } else {
            self.name.trim()
        };
        if name.is_empty()
            || matches!(name, "." | "..")
            || name.contains('/')
            || name.chars().any(char::is_control)
        {
            return Err("Enter a single folder name, without slashes.");
        }
        Ok(self.parent.join(Path::new(name)))
    }
}
