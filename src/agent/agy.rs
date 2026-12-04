//! Antigravity CLI (agy).
//!
//! agy holds a lock open for the conversation it is running, at
//! `<data dir>/presence/<conversation id>.lock`, so the conversation id is read
//! off the process's open files. `agy --conversation <id>` continues it.

use std::path::Path;

use super::args::{self, Flags};
use super::{Adapter, ResumeOptions};
use crate::platform;

pub struct Agy;

/// From `agy --help`.
const FLAGS: Flags = Flags {
    value: &[
        "--add-dir",
        "--agent",
        "--conversation",
        "-r",
        "--resume",
        "--effort",
        "--input-format",
        "--json-schema",
        "--log-file",
        "--mode",
        "--model",
        "--output-format",
        "--print-timeout",
        "--project",
        "--settings",
        "-p",
        "--print",
        "--prompt",
        "-i",
        "--prompt-interactive",
    ],
    variadic: &[],
    optional: &[],
    drop: &[
        "--conversation",
        "-r",
        "--resume",
        "-c",
        "--continue",
        "--new-project",
        "-p",
        "--print",
        "--prompt",
        "-i",
        "--prompt-interactive",
        "--input-format",
        "--output-format",
        "--json-schema",
        "--print-timeout",
    ],
};

impl Adapter for Agy {
    fn kind(&self) -> &'static str {
        "agy"
    }

    fn program_end(&self, cmdline: &[String]) -> Option<usize> {
        super::find_program(cmdline, "agy", &[])
    }

    fn session_id(&self, pid: u32) -> Option<String> {
        platform::open_files(pid).iter().find_map(|p| conversation_id_from(p))
    }

    fn resume(&self, program: &[String], args: &[String], session_id: &str, _opts: ResumeOptions) -> Vec<String> {
        let args: Vec<String> = args.iter().map(|a| long(a)).collect();
        let mut cmd = program.to_vec();
        cmd.extend(args::keep(&args, &FLAGS));
        cmd.extend(["--conversation".to_string(), session_id.to_string()]);
        cmd
    }
}

/// agy parses flags the Go way, where `-model` means `--model`. Short aliases
/// (`-r`) stay as they are.
fn long(arg: &str) -> String {
    let name = arg.split('=').next().unwrap_or(arg);
    if arg.starts_with('-') && !arg.starts_with("--") && name.len() > 2 {
        format!("-{arg}")
    } else {
        arg.to_string()
    }
}

/// The conversation id in a presence lock's path, if it is one.
fn conversation_id_from(path: &Path) -> Option<String> {
    if path.extension()? != "lock" || path.parent()?.file_name()? != "presence" {
        return None;
    }
    let id = path.file_stem()?.to_str()?;
    (!id.is_empty()).then(|| id.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn reads_conversation_ids_from_paths() {
        let p = Path::new("/home/user/.gemini/antigravity-cli/presence/0a1b-beef.lock");
        assert_eq!(conversation_id_from(p).as_deref(), Some("0a1b-beef"));
        assert_eq!(
            conversation_id_from(Path::new("/home/user/.gemini/antigravity-cli/cli.log")),
            None
        );
        assert_eq!(conversation_id_from(Path::new("/tmp/other/x.lock")), None);
    }

    #[test]
    fn resumes() {
        let cmd = v(&[
            "agy",
            "-model",
            "fast",
            "--dangerously-skip-permissions",
            "-r",
            "old",
            "-i",
            "fix the build",
            "--mode=plan",
        ]);
        let resume = Agy.resume(&cmd[..1], &cmd[1..], "new", ResumeOptions::default());
        assert_eq!(
            resume,
            v(&[
                "agy",
                "--model",
                "fast",
                "--dangerously-skip-permissions",
                "--mode=plan",
                "--conversation",
                "new"
            ])
        );
    }
}
