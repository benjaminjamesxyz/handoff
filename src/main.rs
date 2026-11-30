//! `handoff` creates and maintains `HANDOFF.md`: the brief a fresh AI coding
//! agent reads before touching a project, so that it repeats no settled
//! decision and retries no dead end. It wires the procedure into the
//! instruction files agents read and, where the harness has hooks, refuses to
//! let a session stop on a stale file.

use std::{
    env, fmt, fs,
    io::{self, IsTerminal, Read},
    ops::Range,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

const FILE: &str = "HANDOFF.md";
const MARKER: &str = "<!-- handoff:v1 -->";
/// Agents load at most the first 200 lines / 25 KiB of a memory file
/// (https://code.claude.com/docs/en/memory#how-it-works).
const MAX_LINES: usize = 200;
const MAX_BYTES: usize = 25 * 1024;
/// Best-effort: a handoff that leaks a secret is worse than one that lacks it.
const SECRETS: &[(&str, &str)] = &[
    ("PRIVATE KEY", "private key"),
    ("ghp_", "GitHub token"),
    ("github_pat_", "GitHub token"),
    ("sk-ant-", "Anthropic key"),
    ("sk-proj-", "OpenAI key"),
    ("AKIA", "AWS access key id"),
    ("xoxb-", "Slack token"),
    ("xoxp-", "Slack token"),
    ("AIza", "Google API key"),
];

const BLOCK_START: &str = "<!-- handoff:procedure v1 -->";
const BLOCK_END: &str = "<!-- /handoff:procedure -->";
/// Any version of the block starts with this.
const BLOCK_PREFIX: &str = "<!-- handoff:procedure ";
/// Project instruction files the procedure goes into, and whether `wire` creates a missing one.
/// Every major coding agent reads `AGENTS.md`, so it is the only one created. The others are
/// wired only when present: Claude Code, for one, reads `AGENTS.md` only when no `CLAUDE.md` exists.
const INSTRUCTION_FILES: &[(&str, bool)] = &[
    ("AGENTS.md", true),
    ("CLAUDE.md", false),
    (".claude/CLAUDE.md", false),
    ("GEMINI.md", false),
];
/// The procedure's shared part. Sent with every request, so it stays short; the syntax
/// lives in `--help`.
const PROCEDURE_BODY: &str = r##"2. Never retry anything under "Tried and failed". Never reopen anything under "Decisions" without a new reason. Obey "Rules and constraints".
3. Record findings as they happen, not at the end, with `handoff add KIND TEXT [flags]` (kinds and flags: `handoff --help`), in the same step as the work they describe:
   - you start a task: `goal "..." --done "the check that proves it"`
   - an approach, command or library fails you: `fail "what was tried" --why "why it failed"`
   - you choose between alternatives: `decision "what" --why "why" --rejected "the other option"`
   - the user states a preference, a constraint or a forbidden action: `rule "..."`
   - something non-obvious bites: `gotcha "the trap" --fix "the workaround"`
   - you finish and verify a piece of work: `done "what" --how "how it was verified"`
   - you learn a command that checks the work: `verify "label" --cmd "command" --expect "healthy result"`
   - only the user can answer something: `question "..."`
   A session can end at any moment.
4. Before ending a turn with work unfinished, make `Next steps` name the exact next action (`handoff add next "..."`; `handoff rm next TEXT` for steps that are done).
5. Keep `HANDOFF.md` under 200 lines and free of secrets."##;

/// Where a procedure block lives: in one project's instruction files, or in omp's user-level
/// instructions, where it applies to every project that has a `HANDOFF.md`.
#[derive(Clone, Copy, PartialEq)]
enum Scope {
    Project,
    Global,
}

fn procedure(scope: Scope) -> String {
    let opening = match scope {
        Scope::Project => {
            "`HANDOFF.md` is what earlier sessions learned: settled decisions, dead ends and their reasons. Follow this without being asked; nobody will remind you.\n1. First action of every session: read `HANDOFF.md`, then run `handoff check`. Where the file and the repo disagree, trust the repo."
        }
        Scope::Global => {
            "`handoff` keeps a `HANDOFF.md` in the projects that use it: what earlier sessions learned, settled decisions, dead ends and their reasons. When the working directory has a `HANDOFF.md`, follow this without being asked; nobody will remind you. To start using it in a project, run `handoff init \"TITLE\"`.\n1. First action of every session in such a project: read `HANDOFF.md`, then run `handoff check`. Where the file and the repo disagree, trust the repo."
        }
    };
    format!(
        "## Handoff procedure (maintained by `handoff`, not by hand)\n{opening}\n{PROCEDURE_BODY}"
    )
}

const HELP: &str = "handoff — keep HANDOFF.md, the brief a fresh AI agent reads before working

  handoff init [TITLE]            create HANDOFF.md and wire the procedure and hooks
  handoff add KIND TEXT [FLAGS]   record one finding
  handoff rm KIND [NUMBER|TEXT]   remove an entry; with neither, list them
  handoff check                   compare the file with git; flag staleness, secrets, size
  handoff wire [--no-hooks]       put the procedure into instruction files and hooks into agent settings
  handoff unwire [--global]        remove the hooks again; --global: omp's user-level wiring
  handoff hook EVENT              what those hooks run: prompt, stop or failure
  handoff install [--to DIR]      copy this binary onto PATH and wire omp for every project
  handoff --version               print the version

KIND       records                     FLAGS
  goal     what to achieve              --done CHECK
  next     one concrete action         (ordered; the first is where the next agent resumes)
  fail     what was tried               --why REASON (required)
  decision what was chosen              --why REASON (required)  --rejected ALTERNATIVE
  rule     a constraint or a never
  gotcha   a trap                       --fix WORKAROUND
  done     what is finished             --how \"verified by ...\" (absent: NOT VERIFIED)
  verify   what a command checks        --cmd COMMAND (required)  --expect RESULT (required)
  question something only the user can answer

Every write restamps the `Updated:` line from git, so `handoff check` can tell
a fresh file from a stale one. Run `handoff check` when a session starts.";

struct Field {
    flag: &'static str,
    label: &'static str,
    required: bool,
    /// Render the value in backticks (commands).
    code: bool,
    /// What to print when the flag is absent.
    absent: &'static str,
}

struct Kind {
    name: &'static str,
    heading: &'static str,
    /// `add` replaces the entry instead of appending.
    single: bool,
    fields: &'static [Field],
}

const PLAIN: Field = Field {
    flag: "",
    label: "",
    required: false,
    code: false,
    absent: "",
};

const F_DONE_WHEN: Field = Field {
    flag: "--done",
    label: "done when",
    ..PLAIN
};
const F_WHY: Field = Field {
    flag: "--why",
    label: "why",
    required: true,
    ..PLAIN
};
const F_WHY_FAILED: Field = Field {
    flag: "--why",
    label: "why it failed",
    required: true,
    ..PLAIN
};
const F_REJECTED: Field = Field {
    flag: "--rejected",
    label: "rejected",
    ..PLAIN
};
const F_FIX: Field = Field {
    flag: "--fix",
    label: "workaround",
    ..PLAIN
};
const F_CMD: Field = Field {
    flag: "--cmd",
    label: "run",
    required: true,
    code: true,
    ..PLAIN
};
const F_EXPECT: Field = Field {
    flag: "--expect",
    label: "expect",
    required: true,
    ..PLAIN
};
const F_HOW: Field = Field {
    flag: "--how",
    label: "verified by",
    absent: "NOT VERIFIED",
    ..PLAIN
};

/// File order: what stops an agent from repeating a mistake comes first.
const KINDS: &[Kind] = &[
    Kind {
        name: "goal",
        heading: "Goal",
        single: true,
        fields: &[F_DONE_WHEN],
    },
    Kind {
        name: "next",
        heading: "Next steps",
        single: false,
        fields: &[],
    },
    Kind {
        name: "fail",
        heading: "Tried and failed — do not retry",
        single: false,
        fields: &[F_WHY_FAILED],
    },
    Kind {
        name: "decision",
        heading: "Decisions — do not reopen without a new reason",
        single: false,
        fields: &[F_WHY, F_REJECTED],
    },
    Kind {
        name: "rule",
        heading: "Rules and constraints",
        single: false,
        fields: &[],
    },
    Kind {
        name: "gotcha",
        heading: "Gotchas",
        single: false,
        fields: &[F_FIX],
    },
    Kind {
        name: "done",
        heading: "Done — do not redo",
        single: false,
        fields: &[F_HOW],
    },
    Kind {
        name: "verify",
        heading: "How to verify",
        single: false,
        fields: &[F_CMD, F_EXPECT],
    },
    Kind {
        name: "question",
        heading: "Open questions",
        single: false,
        fields: &[],
    },
];

fn kind(name: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|kind| kind.name == name)
}

fn missing_section(heading: &str) -> String {
    format!("`## {heading}` is missing from {FILE}; restore the heading")
}

/// Everything the `Updated:` line knows about the repository.
struct Repo {
    in_repo: bool,
    /// `None` on a detached HEAD.
    branch: Option<String>,
    head: Option<String>,
    /// `git status --porcelain` lines; untracked files included.
    changed: Vec<String>,
}

impl Repo {
    fn read() -> Self {
        Self {
            in_repo: git_line(&["rev-parse", "--is-inside-work-tree"]).is_some(),
            branch: git_line(&["branch", "--show-current"]),
            head: git_line(&["rev-parse", "--verify", "HEAD"]),
            changed: git_line(&["status", "--porcelain"])
                .map(|status| {
                    status
                        .lines()
                        .filter(|line| !line.ends_with(FILE))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    fn head_short(&self) -> Option<&str> {
        self.head
            .as_deref()
            .map(|head| head.get(..7).unwrap_or(head))
    }

    /// One line of git facts, headed by `stamp`.
    fn summary(&self, stamp: &str) -> String {
        if !self.in_repo {
            return format!("{stamp} · no git repository");
        }
        let branch = self.branch.as_deref().unwrap_or("detached");
        match self.head_short() {
            Some(head) => format!(
                "{stamp} · branch `{branch}` · HEAD `{head}` · tree: {}",
                tree(self.changed.len())
            ),
            None => format!("{stamp} · branch `{branch}` · no commits yet"),
        }
    }
}

/// First line of a git command's output; `None` when it fails or prints nothing.
fn git_line(args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !line.is_empty()).then_some(line)
}

fn tree(changed: usize) -> String {
    if changed == 0 {
        "clean".to_string()
    } else {
        format!("dirty ({changed} paths)")
    }
}

fn updated_line(repo: &Repo) -> String {
    format!("Updated: {}", repo.summary(&now_rfc3339()))
}

fn set_meta(lines: &mut [String], repo: &Repo) -> Result<(), String> {
    let i = lines
        .iter()
        .position(|line| line.starts_with("Updated: "))
        .ok_or_else(|| format!("`Updated:` line is missing from {FILE}; restore it by hand"))?;
    lines[i] = updated_line(repo);
    Ok(())
}

#[derive(Debug, Default, PartialEq)]
struct Meta {
    line: String,
    branch: Option<String>,
    head: Option<String>,
    changed: Option<usize>,
}

fn parse_meta(lines: &[String]) -> Meta {
    let Some(line) = lines.iter().find(|line| line.starts_with("Updated: ")) else {
        return Meta::default();
    };
    let part = |prefix: &str| {
        line.split(" · ")
            .find_map(|part| part.strip_prefix(prefix))
            .map(|value| value.trim_end_matches('`').to_string())
    };
    let changed = line
        .split(" · ")
        .find_map(|part| part.strip_prefix("tree: "))
        .and_then(|tree| match tree {
            "clean" => Some(0),
            tree => tree
                .strip_prefix("dirty (")?
                .split(' ')
                .next()?
                .parse()
                .ok(),
        });
    Meta {
        line: line.clone(),
        branch: part("branch `"),
        head: part("HEAD `"),
        changed,
    }
}

fn now_rfc3339() -> String {
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0);
    rfc3339(unix as i64)
}

/// UTC date and time of a Unix timestamp, e.g. `2026-11-30T10:11:22Z`.
fn rfc3339(unix: i64) -> String {
    let (days, secs) = (unix.div_euclid(86_400), unix.rem_euclid(86_400));
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

/// Days since 1970-01-01 to a proleptic Gregorian date, by Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

fn load() -> Result<String, String> {
    let dir = env::current_dir()
        .map(|dir| dir.display().to_string())
        .unwrap_or_default();
    let text = fs::read_to_string(FILE).map_err(|err| {
        format!("cannot read {FILE} in `{dir}`: {err} (run `handoff init` if it does not exist)")
    })?;
    if !text.contains(MARKER) {
        return Err(format!(
            "{FILE} was not written by `handoff` (no `{MARKER}`); not touching it"
        ));
    }
    Ok(text)
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, text).map_err(|err| format!("cannot write {}: {err}", tmp.display()))?;
    swap_in(&tmp, path)
}

/// Move `tmp` over `dest`; on failure remove `tmp` and say why.
/// shortcut: `rename` over an existing file is not atomic on Windows; fine for a Linux/macOS CLI.
fn swap_in(tmp: &Path, dest: &Path) -> Result<(), String> {
    fs::rename(tmp, dest).map_err(|err| {
        let _ = fs::remove_file(tmp);
        format!("cannot replace {}: {err}", dest.display())
    })
}

fn to_lines(text: &str) -> Vec<String> {
    text.trim_end_matches('\n')
        .split('\n')
        .map(String::from)
        .collect()
}

fn render(lines: &[String]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// Line range of a section body: after its heading, up to the next `## `.
fn section(lines: &[String], heading: &str) -> Option<Range<usize>> {
    let title = format!("## {heading}");
    let start = lines.iter().position(|line| line == &title)? + 1;
    let end = lines[start..]
        .iter()
        .position(|line| line.starts_with("## "))
        .map_or(lines.len(), |i| start + i);
    Some(start..end)
}

/// The text of an entry, without its `- ` prefix and its stamp comment.
fn body_of(line: &str) -> Option<&str> {
    let body = line.strip_prefix("- ")?;
    let unstamped = body
        .strip_suffix("-->")
        .and_then(|rest| rest.rsplit_once(" <!-- "))
        .map(|(text, _)| text);
    Some(unstamped.unwrap_or(body))
}

fn entries(lines: &[String], range: Range<usize>) -> Vec<(usize, &str)> {
    range
        .filter_map(|i| body_of(&lines[i]).map(|body| (i, body)))
        .collect()
}

/// Two entries about the same thing, whatever their wording or whitespace.
fn same_subject(a: &str, b: &str) -> bool {
    let subject = |text: &str| {
        text.split(" — ")
            .next()
            .unwrap_or(text)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    subject(a) == subject(b)
}

/// Put a new entry after the last non-blank line of the section body.
fn insert(lines: &mut Vec<String>, range: Range<usize>, line: String) {
    let start = range.start;
    let at = range
        .rev()
        .find(|&i| !lines[i].trim().is_empty())
        .map_or(start, |i| i + 1);
    lines.insert(at, line);
}

/// Copy the running binary into a directory on PATH (default `~/.local/bin`).
fn install(args: &[&str]) -> Result<(), String> {
    let dir = match args {
        [] => {
            let home = env::home_dir()
                .ok_or_else(|| "cannot find the home directory; pass `--to DIR`".to_string())?;
            home.join(".local/bin")
        }
        ["--to", dir] => PathBuf::from(dir),
        _ => return Err(format!("`handoff install [--to DIR]`\n\n{HELP}")),
    };
    let exe = env::current_exe().map_err(|err| format!("cannot locate this binary: {err}"))?;
    let name = exe
        .file_name()
        .ok_or_else(|| format!("{} has no file name", exe.display()))?;
    let dest = dir.join(name);

    if same_file(&exe, &dest) {
        println!("already installed: {}", dest.display());
    } else {
        fs::create_dir_all(&dir)
            .map_err(|err| format!("cannot create {}: {err}", dir.display()))?;
        let tmp = dir.join(format!(".{}.tmp", name.to_string_lossy()));
        fs::copy(&exe, &tmp).map_err(|err| format!("cannot copy to {}: {err}", tmp.display()))?;
        swap_in(&tmp, &dest)?;
        println!("installed {}", dest.display());
        let on_path = env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .any(|path| same_file(&path, &dir));
        if !on_path {
            println!(
                "It is not on PATH; add this to your shell profile:\n  export PATH=\"{}:$PATH\"",
                dir.display()
            );
        }
    }
    // A binary on PATH is only half of it: omp must also know to use it, in every project.
    let mut report = Vec::new();
    wire_omp_global(&mut report)?;
    for line in report {
        println!("{line}");
    }
    Ok(())
}

/// Whether two paths name the same existing file.
fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

#[derive(Debug, PartialEq)]
enum Wiring {
    Current,
    Stale,
    Missing,
}

fn procedure_block(scope: Scope) -> String {
    format!("{BLOCK_START}\n{}\n{BLOCK_END}", procedure(scope))
}

fn wiring(text: &str, scope: Scope) -> Wiring {
    if text.contains(&procedure_block(scope)) {
        Wiring::Current
    } else if text.contains(BLOCK_PREFIX) {
        Wiring::Stale
    } else {
        Wiring::Missing
    }
}

/// `text` with the current procedure block, where an old one was or after everything else.
fn wired(text: &str, scope: Scope) -> String {
    let block = procedure_block(scope);
    let old = block_bounds(text);
    let Some((start, end)) = old else {
        let mut out = text.trim_end_matches('\n').to_string();
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        return format!("{out}{block}\n");
    };
    // Keep exactly one newline before whatever followed the old block.
    let after = &text[end..];
    let gap = if after.starts_with('\n') { "" } else { "\n" };
    format!("{}{block}{gap}{after}", &text[..start])
}

/// `text` without its procedure block and the blank line that separated it.
fn unwired(text: &str) -> String {
    let Some((start, end)) = block_bounds(text) else {
        return text.to_string();
    };
    let after = text[end..].strip_prefix('\n').unwrap_or("");
    let before = text[..start].trim_end_matches('\n');
    match (before, after) {
        ("", "") => String::new(),
        ("", rest) => format!("{rest}\n"),
        (head, "") => format!("{head}\n"),
        (head, rest) => format!("{head}\n\n{rest}"),
    }
}

/// Start and end (past the end marker) of the block in `text`, if a whole one is there.
fn block_bounds(text: &str) -> Option<(usize, usize)> {
    let start = text.find(BLOCK_PREFIX)?;
    let end = text[start..].find(BLOCK_END)? + start + BLOCK_END.len();
    Some((start, end))
}

const CLAUDE_SETTINGS: &str = ".claude/settings.json";
const OMP_HOOK: &str = ".omp/hooks/pre/handoff.ts";
/// What `handoff wire` installs for omp; it only forwards omp's events to `handoff hook`.
const OMP_HOOK_SOURCE: &str = include_str!("../hooks/omp-handoff.ts");
/// Marks our entries inside an agent's own hook configuration.
const HOOK_COMMAND: &str = "handoff hook ";

const GATE: &str = "Update HANDOFF.md before stopping; the next session would otherwise start from a stale picture. Record only what applies to the work you just did:
- a dead end you hit:      handoff add fail \"what was tried\" --why \"why it failed\"
- a choice you settled:    handoff add decision \"what\" --why \"why\" --rejected \"alternative\"
- work you finished:       handoff add done \"what\" --how \"how it was verified\"
- a trap or a constraint:  handoff add gotcha \"the trap\" --fix \"the workaround\"   or   handoff add rule \"the constraint\"
- the exact next action:   handoff add next \"...\"
Any `handoff add` also restamps the file. If nothing applies, record the next action alone. Then stop again with your normal final answer; do not describe this bookkeeping unless asked.";

/// Put the procedure into every instruction file an agent reads, and unless `hooks` is false,
/// the hooks into every harness that can run them. Returns the lines to show the user.
fn wire(hooks: bool) -> Result<Vec<String>, String> {
    let mut report = Vec::new();
    let mut carriers = Vec::new();
    for &(file, create) in INSTRUCTION_FILES {
        let path = Path::new(file);
        let exists = path.exists();
        if !exists && !create {
            continue;
        }
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
            Err(err) => return Err(format!("cannot read {file}: {err}")),
        };
        if wiring(&text, Scope::Project) != Wiring::Current {
            write_atomic(path, &wired(&text, Scope::Project))?;
            report.push(format!("wired the procedure into {file}"));
        }
        carriers.push(file);
    }
    report.push(format!(
        "Agents that read {} follow the handoff procedure on their own.",
        carriers.join(", ")
    ));
    if hooks {
        wire_hooks(&mut report)?;
    }
    if !on_path("handoff") {
        report.push(
            "`handoff` is not on PATH, so those agents cannot run it: `handoff install`"
                .to_string(),
        );
    }
    // Wiring changed files; restamp so `check` does not blame the next session for it.
    if let Ok(text) = load() {
        let mut lines = to_lines(&text);
        set_meta(&mut lines, &Repo::read())?;
        write_atomic(Path::new(FILE), &render(&lines))?;
    }
    Ok(report)
}

/// Hook the harnesses that can run them: Claude Code through `.claude/settings.json`, omp
/// through a project hook file. Each gets the brief before a prompt, the stop gate and the
/// failure nudge; see `hook`.
fn wire_hooks(report: &mut Vec<String>) -> Result<(), String> {
    let path = Path::new(CLAUDE_SETTINGS);
    match read_settings() {
        Ok(mut settings) => {
            let mut hooks = settings["hooks"].as_object().cloned().unwrap_or_default();
            if update_hooks(&mut hooks, true) {
                settings["hooks"] = Value::Object(hooks);
                write_json(path, &settings)?;
                report.push(format!(
                    "wired hooks into {CLAUDE_SETTINGS} (Claude Code): brief, stop gate, failure nudge"
                ));
            }
        }
        Err(problem) => report.push(format!(
            "{problem}; fix it and run `handoff wire` again to hook Claude Code"
        )),
    }
    if fs::read_to_string(OMP_HOOK).ok().as_deref() != Some(OMP_HOOK_SOURCE) {
        fs::create_dir_all(
            Path::new(OMP_HOOK)
                .parent()
                .expect("a file path has a parent"),
        )
        .map_err(|err| format!("cannot create the directory of {OMP_HOOK}: {err}"))?;
        write_atomic(Path::new(OMP_HOOK), OMP_HOOK_SOURCE)?;
        report.push(format!(
            "wired {OMP_HOOK} (omp): brief, stop gate, failure nudge"
        ));
    }
    Ok(())
}

/// Remove the hooks from this project, or with `--global` omp's user-level wiring instead.
fn unwire(flags: &[&str]) -> Result<(), String> {
    match flags {
        [] => {}
        ["--global"] => return unwire_omp_global(),
        _ => return Err(format!("`handoff unwire [--global]`\n\n{HELP}")),
    }
    if fs::read_to_string(CLAUDE_SETTINGS).is_ok_and(|text| text.contains(HOOK_COMMAND)) {
        let mut settings = read_settings()?;
        let mut hooks = settings["hooks"].as_object().cloned().unwrap_or_default();
        update_hooks(&mut hooks, false);
        if hooks.is_empty() {
            if let Some(object) = settings.as_object_mut() {
                object.remove("hooks");
            }
        } else {
            settings["hooks"] = Value::Object(hooks);
        }
        write_json(Path::new(CLAUDE_SETTINGS), &settings)?;
        println!("removed the hooks from {CLAUDE_SETTINGS}");
    }
    if Path::new(OMP_HOOK).exists() {
        fs::remove_file(OMP_HOOK).map_err(|err| format!("cannot remove {OMP_HOOK}: {err}"))?;
        println!("removed {OMP_HOOK}");
    }
    Ok(())
}

/// omp's user directory: its instructions and hooks apply to every omp session.
fn omp_agent_dir() -> Result<PathBuf, String> {
    if let Some(dir) = env::var_os("PI_CODING_AGENT_DIR") {
        return Ok(PathBuf::from(dir));
    }
    env::home_dir()
        .map(|home| home.join(".omp/agent"))
        .ok_or_else(|| "cannot find omp's user directory; set PI_CODING_AGENT_DIR".to_string())
}

/// Make omp follow the procedure in every project that has a `HANDOFF.md`: a user-level hook,
/// and the procedure block in omp's user-level instructions.
fn wire_omp_global(report: &mut Vec<String>) -> Result<(), String> {
    let agent = omp_agent_dir()?;
    let hook = agent.join("hooks/pre/handoff.ts");
    if fs::read_to_string(&hook).ok().as_deref() != Some(OMP_HOOK_SOURCE) {
        fs::create_dir_all(hook.parent().expect("a file path has a parent"))
            .map_err(|err| format!("cannot create the directory of {}: {err}", hook.display()))?;
        write_atomic(&hook, OMP_HOOK_SOURCE)?;
        report.push(format!(
            "wired the omp hook {} (every omp session)",
            hook.display()
        ));
    }
    let agents = agent.join("AGENTS.md");
    let text = match fs::read_to_string(&agents) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(format!("cannot read {}: {err}", agents.display())),
    };
    if wiring(&text, Scope::Global) != Wiring::Current {
        write_atomic(&agents, &wired(&text, Scope::Global))?;
        report.push(format!(
            "wired the procedure into {} (every omp session)",
            agents.display()
        ));
    }
    Ok(())
}

/// Undo `wire_omp_global`. Whatever else is in omp's user-level instructions stays.
fn unwire_omp_global() -> Result<(), String> {
    let agent = omp_agent_dir()?;
    let hook = agent.join("hooks/pre/handoff.ts");
    if fs::read_to_string(&hook).is_ok_and(|text| text == OMP_HOOK_SOURCE) {
        fs::remove_file(&hook).map_err(|err| format!("cannot remove {}: {err}", hook.display()))?;
        println!("removed {}", hook.display());
    }
    let agents = agent.join("AGENTS.md");
    if let Ok(text) = fs::read_to_string(&agents)
        && text.contains(BLOCK_PREFIX)
    {
        let rest = unwired(&text);
        if rest.is_empty() {
            fs::remove_file(&agents)
                .map_err(|err| format!("cannot remove {}: {err}", agents.display()))?;
        } else {
            write_atomic(&agents, &rest)?;
        }
        println!("removed the procedure from {}", agents.display());
    }
    Ok(())
}

/// The project's Claude Code settings, or why they cannot be edited.
fn read_settings() -> Result<Value, String> {
    let text = fs::read_to_string(CLAUDE_SETTINGS).unwrap_or_default();
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    match serde_json::from_str(&text) {
        Ok(settings @ Value::Object(_)) => Ok(settings),
        Ok(_) => Err(format!("{CLAUDE_SETTINGS} is not a JSON object")),
        Err(err) => Err(format!("{CLAUDE_SETTINGS} is not valid JSON ({err})")),
    }
}

fn write_json(path: &Path, settings: &Value) -> Result<(), String> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    let mut text = serde_json::to_string_pretty(settings).expect("serializing JSON cannot fail");
    text.push('\n');
    write_atomic(path, &text)
}

/// The hook groups for Claude Code, by event.
fn claude_hooks() -> [(&'static str, Value); 3] {
    [
        ("UserPromptSubmit", hook_group("", "prompt")),
        ("Stop", hook_group("", "stop")),
        ("PostToolUseFailure", hook_group("Bash", "failure")),
    ]
}

fn hook_group(matcher: &str, event: &str) -> Value {
    json!({
        "matcher": matcher,
        "hooks": [{
            "type": "command",
            // The guard keeps a missing binary from failing every prompt or stop.
            "command": format!("command -v handoff >/dev/null 2>&1 || exit 0; exec {HOOK_COMMAND}{event}"),
            "timeout": 15,
        }],
    })
}

fn is_ours(group: &Value) -> bool {
    group["hooks"].as_array().is_some_and(|handlers| {
        handlers.iter().any(|handler| {
            handler["command"]
                .as_str()
                .is_some_and(|command| command.contains(HOOK_COMMAND))
        })
    })
}

/// Add our groups to, or remove them from, a `hooks` object. `false` when it already is as wanted.
fn update_hooks(hooks: &mut serde_json::Map<String, Value>, add: bool) -> bool {
    let before = hooks.clone();
    for (event, group) in claude_hooks() {
        match hooks.get_mut(event).and_then(Value::as_array_mut) {
            Some(groups) => {
                groups.retain(|group| !is_ours(group));
                if add {
                    groups.push(group);
                }
            }
            None if add => {
                hooks.insert(event.to_string(), json!([group]));
            }
            None => {}
        }
    }
    hooks.retain(|_, groups| groups.as_array().is_none_or(|groups| !groups.is_empty()));
    hooks != &before
}

/// Which harnesses currently have our hooks.
fn hook_carriers() -> Vec<&'static str> {
    let claude = fs::read_to_string(CLAUDE_SETTINGS).is_ok_and(|text| text.contains(HOOK_COMMAND));
    let omp = Path::new(OMP_HOOK).is_file();
    let omp_user = omp_agent_dir().is_ok_and(|agent| agent.join("hooks/pre/handoff.ts").is_file());
    [
        claude.then_some("Claude Code"),
        omp.then_some("omp"),
        omp_user.then_some("omp (every project)"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Whether a command of this name can be found on PATH.
fn on_path(command: &str) -> bool {
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .any(|dir| dir.join(command).is_file())
}

fn init(rest: &[&str]) -> Result<(), String> {
    if Path::new(FILE).exists() {
        return Err(format!(
            "{FILE} already exists; record findings with `handoff add`"
        ));
    }
    let title = if rest.is_empty() {
        env::current_dir()
            .ok()
            .and_then(|dir| {
                dir.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "untitled".to_string())
    } else {
        rest.join(" ")
    };
    // Wiring first: the recorded tree then already contains the files wiring created.
    let report = wire(true)?;
    let mut lines = vec![
        MARKER.to_string(),
        format!("# Handoff: {title}"),
        String::new(),
        updated_line(&Repo::read()),
    ];
    lines.extend(
        [
            "",
            "> **Next agent:** read this whole file before changing anything, then run `handoff check`.",
            "> Where this file and the repo disagree, trust the repo. Record every finding as you go",
            "> with `handoff add`: a session can end at any moment.",
        ]
        .map(String::from),
    );
    for kind in KINDS {
        lines.extend([String::new(), format!("## {}", kind.heading)]);
    }
    write_atomic(Path::new(FILE), &render(&lines))?;
    println!("created {FILE}");
    for line in report {
        println!("{line}");
    }
    Ok(())
}

fn add(args: &[&str]) -> Result<(), String> {
    let Some((name, rest)) = args.split_first() else {
        return Err(format!("`handoff add` needs a KIND\n\n{HELP}"));
    };
    let Some(kind) = kind(name) else {
        return Err(format!("unknown KIND `{name}`\n\n{HELP}"));
    };

    let mut text = None;
    let mut values: Vec<Option<&str>> = vec![None; kind.fields.len()];
    let mut args = rest.iter().copied();
    while let Some(arg) = args.next() {
        match kind.fields.iter().position(|field| field.flag == arg) {
            Some(n) => {
                values[n] = Some(
                    args.next()
                        .ok_or_else(|| format!("{} needs a value", kind.fields[n].flag))?,
                );
            }
            None if arg.starts_with("--") => {
                let flags: Vec<&str> = kind.fields.iter().map(|field| field.flag).collect();
                return Err(format!(
                    "unknown flag `{arg}` for `{}`; valid: {}",
                    kind.name,
                    flags.join(" ")
                ));
            }
            None if text.is_none() => text = Some(arg),
            None => {
                return Err(format!(
                    "unexpected argument `{arg}`; pass the text as one quoted argument"
                ));
            }
        }
    }
    let text = text.ok_or_else(|| format!("`handoff add {}` needs TEXT", kind.name))?;
    for (field, value) in kind.fields.iter().zip(&values) {
        if field.required && value.is_none() {
            return Err(format!(
                "`handoff add {}` needs {} ({})",
                kind.name, field.flag, field.label
            ));
        }
    }

    let text = one_line(text);
    let mut line = format!("- {text}");
    for (field, value) in kind.fields.iter().zip(values) {
        let value = match value {
            Some(value) => {
                let tick = if field.code { "`" } else { "" };
                format!("{tick}{}{tick}", one_line(value))
            }
            None if field.absent.is_empty() => continue,
            None => field.absent.to_string(),
        };
        line.push_str(&format!(" — {}: {value}", field.label));
    }

    let mut lines = to_lines(&load()?);
    let range = section(&lines, kind.heading).ok_or_else(|| missing_section(kind.heading))?;
    if !kind.single
        && entries(&lines, range.clone())
            .iter()
            .any(|(_, body)| same_subject(body, &text))
    {
        return Err(format!(
            "already recorded in `{}`; to change it, `handoff rm {} …` first",
            kind.heading, kind.name
        ));
    }
    if kind.single {
        let old: Vec<usize> = entries(&lines, range).into_iter().map(|(i, _)| i).collect();
        for i in old.into_iter().rev() {
            lines.remove(i);
        }
    }
    let range = section(&lines, kind.heading).ok_or_else(|| missing_section(kind.heading))?;

    let repo = Repo::read();
    let head = repo.head_short().unwrap_or("no-head");
    line.push_str(&format!(" <!-- {} {head} -->", now_rfc3339()));
    insert(&mut lines, range, line.clone());
    set_meta(&mut lines, &repo)?;
    write_atomic(Path::new(FILE), &render(&lines))?;
    println!(
        "recorded in `{}`: {}",
        kind.heading,
        body_of(&line).unwrap_or_default()
    );
    Ok(())
}

fn remove(args: &[&str]) -> Result<(), String> {
    let [name, which @ ..] = args else {
        return Err(format!("`handoff rm KIND [NUMBER|TEXT]`\n\n{HELP}"));
    };
    let Some(kind) = kind(name) else {
        return Err(format!("unknown KIND `{name}`\n\n{HELP}"));
    };
    let mut lines = to_lines(&load()?);
    let range = section(&lines, kind.heading).ok_or_else(|| missing_section(kind.heading))?;
    let entries = entries(&lines, range);
    let index = match which {
        [] => {
            println!("entries in `{}`:", kind.heading);
            for (n, (_, body)) in entries.iter().enumerate() {
                println!("  {}: {body}", n + 1);
            }
            return Err(format!("say which one: `handoff rm {} NUMBER`", kind.name));
        }
        [which] => match which.parse::<usize>() {
            Ok(n) if n >= 1 && n <= entries.len() => n - 1,
            Ok(n) => {
                return Err(format!(
                    "`{}` has {} entries; there is no #{n}",
                    kind.heading,
                    entries.len()
                ));
            }
            Err(_) => {
                let needle = which.to_lowercase();
                let hits: Vec<usize> = entries
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, body))| body.to_lowercase().contains(&needle))
                    .map(|(n, _)| n)
                    .collect();
                match hits.as_slice() {
                    [] => return Err(format!("no entry in `{}` contains {which:?}", kind.heading)),
                    [n] => *n,
                    _ => {
                        return Err(format!(
                            "{which:?} matches {} entries in `{}`; use the number",
                            hits.len(),
                            kind.heading
                        ));
                    }
                }
            }
        },
        _ => return Err("give one entry number or substring".to_string()),
    };
    let (i, body) = (entries[index].0, entries[index].1.to_string());
    lines.remove(i);

    let repo = Repo::read();
    set_meta(&mut lines, &repo)?;
    write_atomic(Path::new(FILE), &render(&lines))?;
    println!("removed from `{}`: {body}", kind.heading);
    Ok(())
}

fn warn(message: impl fmt::Display) -> usize {
    println!("WARN  {message}");
    1
}

fn quoted(value: Option<&str>) -> String {
    value.map_or("(none)".to_string(), |value| format!("`{value}`"))
}

/// Everything `handoff check` reports, before it is worded for a terminal or a hook.
struct Audit {
    lines: usize,
    bytes: usize,
    recorded: String,
    current: String,
    /// The repository moved on since the last write: why a session must not stop yet.
    stale: Vec<String>,
    /// Everything else that is wrong with the file.
    other: Vec<String>,
    changed_paths: Vec<String>,
    carriers: Vec<&'static str>,
    hooks: Vec<&'static str>,
    checks: Vec<String>,
}

impl Audit {
    /// A few lines for the start of a turn: the state of the file, then the rule.
    fn brief(&self) -> String {
        let state = self
            .current
            .split_once(" · ")
            .map_or(self.current.as_str(), |(_, state)| state);
        let mut brief = if self.stale.is_empty() {
            format!("[handoff] HANDOFF.md is up to date with the repository ({state}).\n")
        } else {
            format!(
                "[handoff] HANDOFF.md is STALE; trust the repository over it:\n{}\n",
                self.stale
                    .iter()
                    .map(|change| format!("  - {change}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        };
        brief.push_str(
            "Read HANDOFF.md before acting on this project. Never retry anything under \"Tried and \
             failed\" and never reopen a \"Decisions\" entry without a new reason. Record findings as \
             you work, in the same step as the work: `goal` when a task starts, `fail --why` on every \
             dead end, `decision --why` on every choice, `done --how` on verified work, `next` for the \
             exact next action (`handoff --help`).",
        );
        if !self.checks.is_empty() {
            brief.push_str("\nRun before continuing: ");
            brief.push_str(&self.checks.join("; "));
            brief.push('.');
        }
        brief
    }
}

fn audit() -> Result<Audit, String> {
    let text = load()?;
    let lines = to_lines(&text);
    let meta = parse_meta(&lines);
    let now = Repo::read();
    let mut audit = Audit {
        lines: lines.len(),
        bytes: text.len(),
        recorded: meta
            .line
            .strip_prefix("Updated: ")
            .unwrap_or_default()
            .to_string(),
        current: now.summary(&now_rfc3339()),
        stale: Vec::new(),
        other: Vec::new(),
        changed_paths: now.changed.iter().take(10).cloned().collect(),
        carriers: Vec::new(),
        hooks: hook_carriers(),
        checks: Vec::new(),
    };
    if lines.len() > MAX_LINES || text.len() > MAX_BYTES {
        audit.other.push(format!(
            "over the budget of {MAX_LINES} lines / 25 KiB; agents drop the rest when they load the \
             file. Prune with `handoff rm`"
        ));
    }
    if meta.line.is_empty() {
        audit
            .other
            .push("`Updated:` line is missing, so the file's age is unknown".to_string());
    }
    if let Some(old) = meta.head.as_deref()
        && now.head_short() != Some(old)
    {
        audit.stale.push(
            match git_line(&["rev-list", "--count", &format!("{old}..HEAD")]) {
                Some(n) => format!(
                    "HEAD moved from `{old}`: {n} commit(s) since the last update, so claims about \
                     the code may be stale"
                ),
                None => format!(
                    "recorded HEAD `{old}` is not in the current history (rebased or switched?); \
                     re-check everything"
                ),
            },
        );
    }
    if meta.branch.is_some() && meta.branch != now.branch {
        audit.stale.push(format!(
            "branch changed: {} -> {}",
            quoted(meta.branch.as_deref()),
            quoted(now.branch.as_deref())
        ));
    }
    if let Some(n) = meta.changed
        && n != now.changed.len()
    {
        audit.stale.push(format!(
            "working tree changed: {} -> {}",
            tree(n),
            tree(now.changed.len())
        ));
    }
    for kind in KINDS
        .iter()
        .filter(|kind| kind.single || kind.name == "next")
    {
        if entries(&lines, section(&lines, kind.heading).unwrap_or_default()).is_empty() {
            audit.other.push(format!("`## {}` is empty", kind.heading));
        }
    }
    for (i, line) in lines.iter().enumerate() {
        for &(needle, what) in SECRETS {
            if line.contains(needle) {
                audit.other.push(format!(
                    "possible {what} on line {}: remove it and name where the secret lives",
                    i + 1
                ));
            }
        }
    }
    for &(file, create) in INSTRUCTION_FILES {
        let path = Path::new(file);
        if !create && !path.exists() {
            continue;
        }
        match fs::read_to_string(path).map_or(Wiring::Missing, |text| wiring(&text, Scope::Project))
        {
            Wiring::Current => audit.carriers.push(file),
            _ => audit.other.push(format!(
                "{file} lacks the current handoff procedure; run `handoff wire`"
            )),
        }
    }
    let heading = kind("verify").map_or("How to verify", |kind| kind.heading);
    audit.checks = entries(&lines, section(&lines, heading).unwrap_or_default())
        .into_iter()
        .map(|(_, body)| body.to_string())
        .collect();
    Ok(audit)
}

fn listed(items: &[&str]) -> String {
    if items.is_empty() {
        "nothing".to_string()
    } else {
        items.join(", ")
    }
}

/// `false` when the file is stale or unusable as it stands.
fn check() -> Result<bool, String> {
    let audit = audit()?;
    println!("{FILE}: {} lines, {} bytes", audit.lines, audit.bytes);
    if !audit.recorded.is_empty() {
        println!("recorded: {}", audit.recorded);
    }
    println!("current:  {}", audit.current);
    let mut problems = 0;
    for change in &audit.stale {
        problems += warn(format_args!("{change}"));
    }
    if audit
        .stale
        .iter()
        .any(|change| change.starts_with("working tree"))
    {
        for path in &audit.changed_paths {
            println!("    {path}");
        }
    }
    for problem in &audit.other {
        problems += warn(format_args!("{problem}"));
    }
    println!("handoff procedure wired into: {}", listed(&audit.carriers));
    println!("hooks wired into: {}", listed(&audit.hooks));
    if !audit.checks.is_empty() {
        println!("\nRun before continuing (this tool never runs them):");
        for check in &audit.checks {
            println!("  {check}");
        }
    }
    Ok(problems == 0)
}

/// What an agent's hooks call. Never fails the hook: a missing or foreign `HANDOFF.md` must not
/// break a session. `2` means "keep working" (the stop gate).
fn hook(event: &str) -> Result<i32, String> {
    if !matches!(event, "prompt" | "stop" | "failure") {
        return Err(format!("`handoff hook prompt|stop|failure`\n\n{HELP}"));
    }
    let Ok(audit) = audit() else {
        return Ok(0);
    };
    let mut text = String::new();
    if !io::stdin().is_terminal() {
        let _ = io::stdin().read_to_string(&mut text);
    }
    let input: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    match event {
        "prompt" => println!("{}", audit.brief()),
        "stop" if audit.stale.is_empty() || input["stop_hook_active"] == json!(true) => {}
        "stop" => {
            eprintln!("HANDOFF.md is behind the work you just did:");
            for change in &audit.stale {
                eprintln!("  {change}");
            }
            for path in &audit.changed_paths {
                eprintln!("    {path}");
            }
            eprintln!("{GATE}");
            return Ok(2);
        }
        "failure" => {
            if let Some(nudge) = failure_nudge(&input) {
                println!("{nudge}");
            }
        }
        _ => unreachable!("checked above"),
    }
    Ok(0)
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Cut `text` to at most `max` characters, for a suggested command.
fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(max).collect::<String>())
    }
}

fn is_error_line(line: &str) -> bool {
    let line = line.to_lowercase();
    [
        "error",
        "failed",
        "panic",
        "not found",
        "no such",
        "denied",
        "traceback",
        "exception",
        "undefined",
        "unresolved",
    ]
    .iter()
    .any(|word| line.contains(word))
}

/// A failed tool call, as the harness reports it on stdin, phrased as the `handoff add fail`
/// that records it. Only Bash: other tools' failures are edits the agent is still making.
fn failure_nudge(input: &Value) -> Option<String> {
    if input["tool_name"] != "Bash" {
        return None;
    }
    let quote = |text: &str| clip(text, 120).replace('"', "'");
    let command = quote(&one_line(input["tool_input"]["command"].as_str()?));
    let error = input["error"].as_str()?;
    let mut lines = error
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("Exit code"));
    let why = quote(
        lines
            .clone()
            .find(|line| is_error_line(line))
            .or_else(|| lines.next())?,
    );
    let context = format!(
        "A command just failed. If it was a dead end, record it now so that nobody retries it:\n  \
         handoff add fail \"{command}\" --why \"{why}\"\nSkip this if it was a typo, a missing file \
         you then created, or a check that merely found nothing."
    );
    Some(
        json!({
            "hookSpecificOutput": {
                "hookEventName": "PostToolUseFailure",
                "additionalContext": context,
            },
        })
        .to_string(),
    )
}

fn run(args: &[&str]) -> Result<i32, String> {
    match args {
        [] | ["help" | "--help" | "-h"] => println!("{HELP}"),
        ["init", rest @ ..] => init(rest)?,
        ["add", rest @ ..] => add(rest)?,
        ["rm", rest @ ..] => remove(rest)?,
        ["check"] => return check().map(|ok| i32::from(!ok)),
        ["wire", flags @ ..] => {
            let hooks = match flags {
                [] => true,
                ["--no-hooks"] => false,
                _ => return Err(format!("`handoff wire [--no-hooks]`\n\n{HELP}")),
            };
            for line in wire(hooks)? {
                println!("{line}");
            }
        }
        ["unwire", flags @ ..] => unwire(flags)?,
        ["hook", event] => return hook(event),
        ["install", rest @ ..] => install(rest)?,
        ["--version" | "-V"] => println!("handoff {}", env!("CARGO_PKG_VERSION")),
        [command, ..] => return Err(format!("unknown command `{command}`\n\n{HELP}")),
    }
    Ok(0)
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let code = match run(&args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("handoff: {err}");
            1
        }
    };
    if code != 0 {
        std::process::exit(code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_at_known_instants() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(951_868_800), "2000-03-01T00:00:00Z");
        assert_eq!(rfc3339(1_709_164_800), "2024-02-29T00:00:00Z");
        assert_eq!(rfc3339(1_795_996_799), "2026-11-29T23:59:59Z");
        assert_eq!(rfc3339(1_795_996_800), "2026-11-30T00:00:00Z");
    }

    #[test]
    fn updated_line_round_trips() {
        let repo = Repo {
            in_repo: true,
            branch: Some("main".to_string()),
            head: Some("0123456789abcdef".to_string()),
            changed: vec!["?? new.rs".to_string()],
        };
        let meta = parse_meta(&[updated_line(&repo)]);
        assert_eq!(
            (meta.branch.as_deref(), meta.head.as_deref(), meta.changed),
            (Some("main"), Some("0123456"), Some(1))
        );
        assert_eq!(parse_meta(&[]), Meta::default());
    }

    #[test]
    fn body_of_strips_only_the_trailing_stamp() {
        assert_eq!(
            body_of(
                "- Keep the <!-- handoff:v1 --> marker — why: x <!-- 2026-11-30T00:00:00Z abc1234 -->"
            ),
            Some("Keep the <!-- handoff:v1 --> marker — why: x")
        );
        assert_eq!(body_of("- written by hand"), Some("written by hand"));
        assert_eq!(body_of("## Goal"), None);
    }

    #[test]
    fn same_subject_ignores_wording_after_the_dash() {
        assert!(same_subject("a  B — why: x", "A b — why: y"));
        assert!(!same_subject("abc", "abd"));
    }

    #[test]
    fn hooks_merge_into_existing_settings_without_touching_them() {
        let settings = json!({
            "permissions": { "allow": ["Bash(make)"] },
            "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "mine.sh" }] }] }
        });
        let mut hooks = settings["hooks"].as_object().cloned().unwrap();
        assert!(update_hooks(&mut hooks, true));
        assert!(!update_hooks(&mut hooks, true));
        let wired = Value::Object(hooks);
        assert_eq!(wired["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(wired["Stop"][0]["hooks"][0]["command"], "mine.sh");
        assert_eq!(
            wired["Stop"][1]["hooks"][0]["command"],
            format!("command -v handoff >/dev/null 2>&1 || exit 0; exec {HOOK_COMMAND}stop")
        );
        assert_eq!(wired["PostToolUseFailure"][0]["matcher"], "Bash");

        let mut hooks = wired.as_object().cloned().unwrap();
        assert!(update_hooks(&mut hooks, false));
        assert!(!update_hooks(&mut hooks, false));
        let unwired = Value::Object(hooks);
        assert_eq!(unwired["Stop"].as_array().unwrap().len(), 1);
        assert!(unwired.get("UserPromptSubmit").is_none());
    }

    #[test]
    fn failure_nudge_offers_the_matching_command() {
        let input = json!({
            "tool_name": "Bash",
            "tool_input": { "command": "cargo   test\n--release" },
            "error": "Exit code 101\nwarning: unused\nerror[E0432]: unresolved import `foo`",
        });
        let nudge = failure_nudge(&input).unwrap();
        assert!(
            nudge.contains(
                r##"handoff add fail \"cargo test --release\" --why \"error[E0432]: unresolved import `foo`\""##
            ),
            "{nudge}"
        );
        assert!(failure_nudge(&json!({ "tool_name": "Edit", "error": "x" })).is_none());
    }
}
