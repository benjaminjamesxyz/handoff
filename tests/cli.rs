//! Runs the built binary in throwaway directories, the way an agent would.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

const EXE: &str = env!("CARGO_BIN_EXE_handoff");

/// A throwaway directory, deleted when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "handoff-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("create scratch dir");
        Self(dir)
    }

    /// An empty git repository with one commit on `main`.
    fn repo() -> Self {
        let dir = Self::new();
        dir.git(&["init", "-q", "-b", "main"]);
        dir.git(&["commit", "-q", "--allow-empty", "-m", "init"]);
        dir
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(&self.0)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn head(&self) -> String {
        let out = Command::new("git")
            .current_dir(&self.0)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("run git");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn handoff(&self, args: &[&str]) -> Output {
        Command::new(EXE)
            .current_dir(&self.0)
            // omp's user directory, so `install` never touches the real one.
            .env("PI_CODING_AGENT_DIR", self.0.join("omp-agent"))
            .args(args)
            .output()
            .expect("run handoff")
    }

    fn ok(&self, args: &[&str]) -> Output {
        let out = self.handoff(args);
        assert!(
            out.status.success(),
            "handoff {args:?} failed:\n{}",
            all_output(&out)
        );
        out
    }

    fn fails(&self, args: &[&str]) -> Output {
        let out = self.handoff(args);
        assert!(!out.status.success(), "handoff {args:?} should have failed");
        out
    }

    fn file(&self) -> String {
        fs::read_to_string(self.0.join("HANDOFF.md")).expect("read HANDOFF.md")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn all_output(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The body of a section: its text up to the next heading.
fn section<'a>(file: &'a str, heading: &str) -> &'a str {
    let (_, rest) = file
        .split_once(&format!("## {heading}\n"))
        .unwrap_or_else(|| panic!("heading `{heading}` missing:\n{file}"));
    rest.split("\n## ").next().unwrap().trim_end()
}

#[test]
fn findings_are_recorded_where_a_fresh_agent_reads_them() {
    let dir = Scratch::repo();
    dir.ok(&["init", "Durable webhook retries"]);
    let file = dir.file();
    assert!(
        file.contains(&format!("HEAD `{}`", &dir.head()[..7])),
        "{file}"
    );
    assert!(
        file.find("## Tried and failed").unwrap() < file.find("## Done").unwrap(),
        "{file}"
    );

    // A fresh file is not ready to resume from: no goal, no next step.
    let out = dir.fails(&["check"]);
    let said = all_output(&out);
    assert!(
        said.contains("`## Goal` is empty") && said.contains("`## Next steps` is empty"),
        "{said}"
    );

    dir.ok(&[
        "add",
        "goal",
        "Retries survive a deploy",
        "--done",
        "scripts/kill_during_retry.sh passes",
    ]);
    dir.ok(&["add", "next", "Make the 3 schedule tests deterministic"]);
    dir.fails(&["add", "bogus", "x"]);

    // A dead end without its reason gets retried, so it is refused.
    dir.fails(&["add", "fail", "LISTEN/NOTIFY to wake workers"]);
    dir.ok(&[
        "add",
        "fail",
        "LISTEN/NOTIFY to wake workers",
        "--why",
        "notifications sent while no worker is connected are lost",
    ]);
    let entry = "- LISTEN/NOTIFY to wake workers — why it failed: notifications sent while no \
                 worker is connected are lost <!-- ";
    assert!(
        section(&dir.file(), "Tried and failed — do not retry").starts_with(entry),
        "{}",
        dir.file()
    );

    // Recording the same dead end again changes nothing.
    let before = dir.file();
    let out = dir.fails(&[
        "add",
        "fail",
        "LISTEN/NOTIFY   to wake WORKERS",
        "--why",
        "other",
    ]);
    assert!(
        all_output(&out).contains("already recorded"),
        "{}",
        all_output(&out)
    );
    assert_eq!(dir.file(), before);

    dir.ok(&[
        "add",
        "done",
        "Worker claims jobs with SKIP LOCKED",
        "--how",
        "test_no_double_claim passes",
    ]);
    dir.ok(&["add", "done", "Backoff schedule"]);
    let file = dir.file();
    let done = section(&file, "Done — do not redo");
    assert!(
        done.contains("Backoff schedule — verified by: NOT VERIFIED")
            && done.contains("verified by: test_no_double_claim passes"),
        "{done}"
    );
    dir.ok(&[
        "add",
        "decision",
        "Queue in Postgres, not Redis",
        "--why",
        "platform team runs no new stateful service",
        "--rejected",
        "Redis streams",
    ]);
    dir.fails(&[
        "add",
        "decision",
        "Queue in Postgres",
        "--rejected",
        "Redis",
    ]);
    dir.fails(&["add", "verify", "Fast check"]);
    dir.ok(&[
        "add",
        "verify",
        "Fast check",
        "--cmd",
        "pytest tests/retries -q",
        "--expect",
        "all pass in about 20s",
    ]);

    let out = dir.ok(&["check"]);
    let said = all_output(&out);
    assert!(
        said.contains("pytest tests/retries -q")
            && said.contains("current:")
            && !said.contains("WARN"),
        "{said}"
    );

    // Work that happened since the last update makes the file stale.
    dir.git(&["commit", "-q", "--allow-empty", "-m", "later"]);
    fs::write(dir.0.join("schedule.py"), "x").unwrap();
    let said = all_output(&dir.fails(&["check"]));
    assert!(
        said.contains("HEAD moved from")
            && said.contains("working tree changed")
            && said.contains("?? schedule.py"),
        "{said}"
    );

    // Recording anything restamps it from git.
    dir.ok(&[
        "add",
        "gotcha",
        "time.sleep races the worker loop",
        "--fix",
        "frozen_clock fixture",
    ]);
    dir.ok(&["check"]);
    dir.git(&["switch", "-q", "-c", "feat/retries"]);
    let said = all_output(&dir.fails(&["check"]));
    assert!(
        said.contains("branch changed: `main` -> `feat/retries`"),
        "{said}"
    );
}

#[test]
fn it_never_edits_a_file_it_did_not_write() {
    let dir = Scratch::new();
    let out = dir.fails(&["add", "rule", "Never edit generated files"]);
    assert!(
        all_output(&out).contains("handoff init"),
        "{}",
        all_output(&out)
    );

    let hand_written = "# Handoff\n\nWritten by an agent from a template.\n";
    fs::write(dir.0.join("HANDOFF.md"), hand_written).unwrap();
    for args in [&["add", "rule", "x"][..], &["rm", "rule", "x"], &["check"]] {
        let out = dir.fails(args);
        assert!(
            all_output(&out).contains("was not written by `handoff`"),
            "{}",
            all_output(&out)
        );
    }
    assert_eq!(dir.file(), hand_written);
    dir.fails(&["init"]);
}

#[test]
fn the_goal_is_replaced_and_entries_can_be_removed() {
    let dir = Scratch::new();
    dir.ok(&["init"]);
    assert!(dir.file().contains("no git repository"), "{}", dir.file());

    dir.ok(&["add", "goal", "First draft"]);
    dir.ok(&["add", "goal", "Ship it", "--done", "make test passes"]);
    let file = dir.file();
    let goal = section(&file, "Goal");
    assert!(
        goal.starts_with("- Ship it — done when: make test passes <!-- ")
            && goal.ends_with(" no-head -->"),
        "{goal}"
    );
    assert!(!dir.file().contains("First draft"));

    dir.ok(&["add", "question", "Email the customer on dead deliveries?"]);
    dir.ok(&["add", "question", "Keep the old timer behind the flag?"]);
    let said = all_output(&dir.fails(&["rm", "question"]));
    assert!(
        said.contains("2: Keep the old timer behind the flag?"),
        "{said}"
    );
    assert!(all_output(&dir.fails(&["rm", "question", "e"])).contains("matches 2 entries"));
    assert!(all_output(&dir.fails(&["rm", "question", "9"])).contains("there is no #9"));
    assert!(all_output(&dir.fails(&["rm", "question", "zzz"])).contains("no entry"));

    dir.ok(&["rm", "question", "old timer"]);
    dir.ok(&["rm", "question", "1"]);
    assert_eq!(section(&dir.file(), "Open questions"), "");

    assert!(all_output(&dir.fails(&["check"])).contains("`## Next steps` is empty"));
    dir.ok(&["add", "next", "Start"]);
    dir.ok(&["check"]);

    // A repository without commits still has a branch.
    dir.git(&["init", "-q", "-b", "main"]);
    let said = all_output(&dir.ok(&["check"]));
    assert!(said.contains("branch `main` · no commits yet"), "{said}");
}

#[test]
fn check_flags_secrets_and_bloat() {
    let dir = Scratch::new();
    dir.ok(&["init"]);
    dir.ok(&["add", "goal", "Ship it"]);
    dir.ok(&["add", "next", "Start"]);
    dir.ok(&["add", "rule", "Deploy with -----BEGIN RSA PRIVATE KEY-----"]);
    let said = all_output(&dir.fails(&["check"]));
    assert!(said.contains("possible private key on line"), "{said}");

    dir.ok(&["rm", "rule", "1"]);
    for n in 0..200 {
        dir.ok(&[
            "add",
            "gotcha",
            &format!("Trap {n}: the fixture is not reset between tests"),
        ]);
    }
    let said = all_output(&dir.fails(&["check"]));
    assert!(said.contains("over the budget"), "{said}");
}

#[test]
fn install_puts_a_working_binary_in_the_target_directory() {
    let dir = Scratch::new();
    let bin = dir.0.join("bin");
    let to = bin.to_str().unwrap();
    let said = all_output(&dir.ok(&["install", "--to", to]));
    assert!(said.contains("is not on PATH"), "{said}");
    dir.fails(&["install", "--into", to]);

    let version = |exe: &Path| {
        let out = Command::new(exe)
            .arg("--version")
            .output()
            .expect("run installed copy");
        assert!(out.status.success(), "{}", all_output(&out));
        all_output(&out)
    };
    let installed = bin.join("handoff");
    assert!(
        version(&installed).starts_with("handoff "),
        "{}",
        version(&installed)
    );

    // Running the installed copy again changes nothing.
    let out = Command::new(&installed)
        .env("PI_CODING_AGENT_DIR", dir.0.join("omp-agent"))
        .args(["install", "--to", to])
        .output()
        .unwrap();
    let said = all_output(&out);
    assert!(
        out.status.success() && said.contains("already installed"),
        "{said}"
    );

    // A stale copy is replaced.
    fs::write(&installed, "not a binary").unwrap();
    dir.ok(&["install", "--to", to]);
    assert!(version(&installed).starts_with("handoff "));

    // Without --to it lands in ~/.local/bin, and omp is wired for every project.
    let install_default = || {
        let out = Command::new(EXE)
            .current_dir(&dir.0)
            .env("HOME", &dir.0)
            .env("PI_CODING_AGENT_DIR", dir.0.join("omp-agent"))
            .arg("install")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", all_output(&out));
        all_output(&out)
    };
    let said = install_default();
    assert!(dir.0.join(".local/bin/handoff").is_file(), "{said}");
    let agent = dir.0.join("omp-agent");
    assert_eq!(
        fs::read_to_string(agent.join("hooks/pre/handoff.ts")).unwrap(),
        include_str!("../hooks/omp-handoff.ts")
    );
    let agents = fs::read_to_string(agent.join("AGENTS.md")).unwrap();
    assert!(
        agents.contains("When the working directory has a `HANDOFF.md`")
            && agents.contains("handoff init"),
        "{agents}"
    );
    let second = install_default();
    // The binary is copied again (it is the test executable, not the installed file); the omp
    // wiring is already in place and is left alone.
    assert!(!second.contains("wired"), "{second}");
    assert_eq!(fs::read_to_string(agent.join("AGENTS.md")).unwrap(), agents);

    // `unwire --global` removes the omp wiring and keeps the user's own instructions.
    fs::write(
        agent.join("AGENTS.md"),
        format!("# My omp rules\n\n{agents}"),
    )
    .unwrap();
    dir.ok(&["unwire", "--global"]);
    assert!(!agent.join("hooks/pre/handoff.ts").exists());
    assert_eq!(
        fs::read_to_string(agent.join("AGENTS.md")).unwrap(),
        "# My omp rules\n"
    );
    dir.fails(&["unwire", "--everywhere"]);
}

#[test]
fn the_procedure_reaches_every_instruction_file_an_agent_reads() {
    const START: &str = "<!-- handoff:procedure v1 -->";
    const END: &str = "<!-- /handoff:procedure -->";

    // A project with no instruction file gets AGENTS.md, and nothing else.
    let dir = Scratch::new();
    dir.ok(&["init"]);
    let agents = fs::read_to_string(dir.0.join("AGENTS.md")).unwrap();
    assert!(
        agents.starts_with(START) && agents.ends_with(&format!("{END}\n")),
        "{agents}"
    );
    assert!(agents.contains("`handoff check`") && agents.contains("handoff add"));
    assert!(!dir.0.join("CLAUDE.md").exists() && !dir.0.join("GEMINI.md").exists());
    dir.ok(&["add", "goal", "Ship it"]);
    dir.ok(&["add", "next", "Start"]);
    let said = all_output(&dir.ok(&["check"]));
    assert!(
        said.contains("handoff procedure wired into: AGENTS.md"),
        "{said}"
    );

    // A removed or outdated block is reported, and `wire` restores it in place.
    fs::write(
        dir.0.join("AGENTS.md"),
        "# My project\n\nRun `make` first.\n",
    )
    .unwrap();
    let said = all_output(&dir.fails(&["check"]));
    assert!(
        said.contains("AGENTS.md lacks the current handoff procedure"),
        "{said}"
    );
    dir.ok(&["wire"]);
    let agents = fs::read_to_string(dir.0.join("AGENTS.md")).unwrap();
    assert!(
        agents.starts_with("# My project\n\nRun `make` first.\n\n<!-- handoff:procedure")
            && agents.ends_with(&format!("{END}\n")),
        "{agents}"
    );
    fs::write(
        dir.0.join("AGENTS.md"),
        agents.replace("`handoff check`", "outdated wording"),
    )
    .unwrap();
    dir.ok(&["wire"]);
    assert!(
        fs::read_to_string(dir.0.join("AGENTS.md"))
            .unwrap()
            .contains("`handoff check`")
    );

    // Files an agent reads instead of AGENTS.md get the block too; absent ones are left alone.
    let dir = Scratch::new();
    fs::write(dir.0.join("CLAUDE.md"), "# Claude\n").unwrap();
    fs::create_dir(dir.0.join(".claude")).unwrap();
    fs::write(dir.0.join(".claude/CLAUDE.md"), "# Claude Code\n").unwrap();
    dir.ok(&["init"]);
    let files = ["AGENTS.md", "CLAUDE.md", ".claude/CLAUDE.md"];
    let mut before = Vec::new();
    for file in files {
        let text = fs::read_to_string(dir.0.join(file)).unwrap();
        assert!(
            text.contains(START) && text.ends_with(&format!("{END}\n")),
            "{file}:\n{text}"
        );
        before.push(fs::read(dir.0.join(file)).unwrap());
    }
    assert!(!dir.0.join("GEMINI.md").exists());
    dir.ok(&["wire"]);
    for (file, was) in files.iter().zip(before) {
        assert_eq!(
            fs::read(dir.0.join(file)).unwrap(),
            was,
            "{file} changed on a second wire"
        );
    }
}

/// Run the binary with something on its stdin, the way an agent's hook does.
fn fed(dir: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(EXE)
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run handoff");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn hooks_make_the_agent_record_without_anyone_reminding_it() {
    let dir = Scratch::repo();
    dir.ok(&["init"]);
    let settings = dir.0.join(".claude/settings.json");
    assert!(
        fs::read_to_string(&settings)
            .unwrap()
            .contains("handoff hook stop")
    );
    assert!(dir.0.join(".omp/hooks/pre/handoff.ts").is_file());
    dir.ok(&["add", "goal", "Ship work.rs"]);

    // Nothing happened since the last write: the gate is silent.
    let out = fed(&dir.0, &["hook", "stop"], "{}");
    assert!(
        out.status.success() && out.stderr.is_empty(),
        "{}",
        all_output(&out)
    );
    let out = dir.ok(&["hook", "prompt"]);
    assert!(
        all_output(&out).contains("HANDOFF.md is up to date"),
        "{}",
        all_output(&out)
    );

    // Work happened: the gate sends the agent back with the commands that record it.
    fs::write(dir.0.join("work.rs"), "fn main() {}").unwrap();
    let said = all_output(&dir.ok(&["hook", "prompt"]));
    assert!(
        said.contains("STALE") && said.contains("working tree changed"),
        "{said}"
    );
    let out = fed(&dir.0, &["hook", "stop"], r#"{"stop_hook_active": false}"#);
    let said = all_output(&out);
    assert_eq!(out.status.code(), Some(2), "{said}");
    assert!(
        said.contains("handoff add fail")
            && said.contains("handoff add next")
            && said.contains("work.rs"),
        "{said}"
    );
    // A hook that is already continuing from a refusal never refuses again.
    let out = fed(&dir.0, &["hook", "stop"], r#"{"stop_hook_active": true}"#);
    assert!(out.status.success(), "{}", all_output(&out));

    // One recording restamps the file, and the session may stop.
    dir.ok(&["add", "next", "Finish work.rs"]);
    let out = fed(&dir.0, &["hook", "stop"], "{}");
    assert!(out.status.success(), "{}", all_output(&out));

    // The same with HANDOFF.md itself under git: writing it is not work.
    dir.git(&["add", "-A"]);
    dir.git(&["commit", "-q", "-m", "wip"]);
    fs::write(dir.0.join("work.rs"), "fn main() { 1 }").unwrap();
    assert_eq!(fed(&dir.0, &["hook", "stop"], "{}").status.code(), Some(2));
    dir.ok(&["add", "done", "Changed work.rs", "--how", "not yet"]);
    let out = fed(&dir.0, &["hook", "stop"], "{}");
    assert!(out.status.success(), "{}", all_output(&out));
    dir.ok(&["check"]);

    // A failed command comes back with the `handoff add fail` that records it.
    let out = fed(
        &dir.0,
        &["hook", "failure"],
        r#"{"tool_name":"Bash","tool_input":{"command":"cargo test"},"error":"Exit code 101\nerror[E0432]: unresolved import"}"#,
    );
    let said = all_output(&out);
    assert!(
        said.contains("additionalContext")
            && said.contains(
                r#"handoff add fail \"cargo test\" --why \"error[E0432]: unresolved import\""#
            ),
        "{said}"
    );
    let out = fed(
        &dir.0,
        &["hook", "failure"],
        r#"{"tool_name":"Edit","error":"x"}"#,
    );
    assert!(out.stdout.is_empty(), "{}", all_output(&out));

    // Without a handoff file every hook stays silent.
    fs::remove_file(dir.0.join("HANDOFF.md")).unwrap();
    for event in ["prompt", "stop", "failure"] {
        let out = dir.ok(&["hook", event]);
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{event}");
    }

    // An existing settings file keeps everything of its own; `unwire` removes only ours.
    let mine = r#"{"permissions":{"allow":["Bash(make)"]},"hooks":{"Stop":[{"hooks":[{"type":"command","command":"mine.sh"}]}]}}"#;
    fs::write(&settings, mine).unwrap();
    dir.ok(&["wire"]);
    let wired = fs::read_to_string(&settings).unwrap();
    assert!(
        wired.contains("mine.sh")
            && wired.contains("Bash(make)")
            && wired.contains("handoff hook stop"),
        "{wired}"
    );
    dir.ok(&["wire"]);
    assert_eq!(fs::read_to_string(&settings).unwrap(), wired);
    dir.ok(&["unwire"]);
    let unwired = fs::read_to_string(&settings).unwrap();
    assert!(
        unwired.contains("mine.sh") && !unwired.contains("handoff hook"),
        "{unwired}"
    );
    assert!(!dir.0.join(".omp/hooks/pre/handoff.ts").exists());

    // Settings that are not JSON are reported and left alone.
    fs::write(&settings, "not json").unwrap();
    let said = all_output(&dir.ok(&["wire"]));
    assert!(
        said.contains("is not valid JSON") && said.contains("fix it"),
        "{said}"
    );
    assert_eq!(fs::read_to_string(&settings).unwrap(), "not json");
}
