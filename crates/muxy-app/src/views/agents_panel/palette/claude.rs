use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use muxy_protocol::SessionId;

const TAIL: u64 = 1 << 20;
const LONGEST: usize = 160;

pub(super) fn last_prompts(home: &Path, wanted: &[SessionId]) -> HashMap<SessionId, String> {
    prompts_by(home, wanted, |pid| claude_terminal(&launch_of(pid)?))
}

fn prompts_by(
    home: &Path,
    wanted: &[SessionId],
    terminal_of: impl Fn(i32) -> Option<SessionId>,
) -> HashMap<SessionId, String> {
    let mut prompts = HashMap::new();
    if wanted.is_empty() {
        return prompts;
    }
    let Ok(entries) = std::fs::read_dir(home.join(".claude/sessions")) else {
        return prompts;
    };
    for entry in entries.flatten() {
        let Some(process) = Process::read(&entry.path()) else {
            continue;
        };
        let Some(session) = terminal_of(process.pid) else {
            continue;
        };
        if !wanted.contains(&session) || prompts.contains_key(&session) {
            continue;
        }
        if let Some(prompt) = transcript(home, &process).and_then(|path| last_prompt(&path)) {
            prompts.insert(session, prompt);
        }
    }
    prompts
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Process {
    pid: i32,
    session_id: String,
    cwd: PathBuf,
    #[serde(default)]
    kind: Option<String>,
}

impl Process {
    fn read(path: &Path) -> Option<Self> {
        if path.extension()? != "json" {
            return None;
        }
        let process: Self = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        process
            .kind
            .as_deref()
            .is_none_or(|kind| kind == "interactive")
            .then_some(process)
    }
}

fn transcript(home: &Path, process: &Process) -> Option<PathBuf> {
    let id = &process.session_id;
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let projects = home.join(".claude/projects");
    let name = format!("{id}.jsonl");
    let folder: String = process
        .cwd
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let direct = projects.join(folder).join(&name);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(&projects)
        .ok()?
        .flatten()
        .map(|entry| entry.path().join(&name))
        .find(|path| path.is_file())
}

fn last_prompt(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let start = file.metadata().ok()?.len().saturating_sub(TAIL);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut tail = Vec::new();
    file.read_to_end(&mut tail).ok()?;
    newest_prompt(&tail, start == 0)
}

fn newest_prompt(tail: &[u8], whole: bool) -> Option<String> {
    let lines: Vec<&[u8]> = tail
        .split(|byte| *byte == b'\n')
        .skip(usize::from(!whole))
        .collect();
    let mut recorded = None;
    for line in lines.into_iter().rev() {
        let Ok(line) = std::str::from_utf8(line) else {
            continue;
        };
        if !line.contains("\"human\"") && !line.contains("\"last-prompt\"") {
            continue;
        }
        let Ok(record) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        if let Some(prompt) = sent_by_human(&record).and_then(shorten) {
            return Some(prompt);
        }
        if recorded.is_none() && record["type"] == "last-prompt" {
            recorded = record["lastPrompt"].as_str().and_then(shorten);
        }
    }
    recorded
}

fn sent_by_human(record: &serde_json::Value) -> Option<&str> {
    match record["type"].as_str()? {
        "user" if record["origin"]["kind"] == "human" => {
            let content = &record["message"]["content"];
            content.as_str().or_else(|| {
                content
                    .as_array()?
                    .iter()
                    .find(|part| part["type"] == "text")?["text"]
                    .as_str()
            })
        }
        "attachment"
            if record["attachment"]["type"] == "queued_command"
                && record["attachment"]["origin"]["kind"] == "human" =>
        {
            record["attachment"]["prompt"].as_str()
        }
        _ => None,
    }
}

fn shorten(prompt: &str) -> Option<String> {
    let words = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = words.chars().take(LONGEST).collect();
    (!short.is_empty()).then_some(short)
}

struct Launch {
    executable: String,
    arguments: Vec<String>,
    environment: Vec<String>,
}

fn claude_terminal(launch: &Launch) -> Option<SessionId> {
    let named = |part: &String| {
        Path::new(part)
            .file_name()
            .is_some_and(|name| name == "claude")
    };
    let claude = named(&launch.executable)
        || launch.arguments.first().is_some_and(named)
        || launch
            .arguments
            .get(1)
            .is_some_and(|script| script.contains("/claude-code/"));
    if !claude {
        return None;
    }
    launch
        .environment
        .iter()
        .find_map(|entry| entry.strip_prefix("MUXY_SESSION_ID="))?
        .parse()
        .ok()
        .and_then(SessionId::new)
}

#[cfg(not(target_os = "macos"))]
fn launch_of(_: i32) -> Option<Launch> {
    None
}

#[cfg(target_os = "macos")]
#[allow(
    unsafe_code,
    reason = "Darwin exposes another process's environment only through sysctl"
)]
fn launch_of(pid: i32) -> Option<Launch> {
    unsafe extern "C" {
        fn sysctl(
            name: *mut std::ffi::c_int,
            namelen: u32,
            oldp: *mut std::ffi::c_void,
            oldlenp: *mut usize,
            newp: *mut std::ffi::c_void,
            newlen: usize,
        ) -> std::ffi::c_int;
    }
    let mut mib = [1, 49, pid];
    let mut bytes = vec![0u8; 256 * 1024];
    let mut length = bytes.len();
    let status = unsafe {
        sysctl(
            mib.as_mut_ptr(),
            3,
            bytes.as_mut_ptr().cast(),
            &raw mut length,
            std::ptr::null_mut(),
            0,
        )
    };
    if status != 0 {
        return None;
    }
    bytes.truncate(length);
    parse_launch(&bytes)
}

#[cfg(target_os = "macos")]
fn parse_launch(bytes: &[u8]) -> Option<Launch> {
    let count = usize::try_from(i32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?)).ok()?;
    let rest = bytes.get(4..)?;
    let end = rest.iter().position(|byte| *byte == 0)?;
    let executable = String::from_utf8_lossy(&rest[..end]).into_owned();
    let rest = &rest[end..];
    let start = rest.iter().position(|byte| *byte != 0)?;
    let mut strings = rest[start..]
        .split(|byte| *byte == 0)
        .map(|part| String::from_utf8_lossy(part).into_owned());
    let arguments = strings.by_ref().take(count).collect();
    let environment = strings.take_while(|entry| !entry.is_empty()).collect();
    Some(Launch {
        executable,
        arguments,
        environment,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_prompt_record_wins_over_older_ones_and_text_that_names_it() {
        let tail = [
            r#"{"type":"assistant","message":"cut short"#,
            r#"{"type":"last-prompt","lastPrompt":"first question"}"#,
            r#"{"type":"last-prompt","lastPrompt":"sync  the\n  other team's code"}"#,
            r#"{"type":"assistant","message":"a record of \"type\":\"last-prompt\" here"}"#,
            "",
        ]
        .join("\n");
        assert_eq!(
            newest_prompt(tail.as_bytes(), false).as_deref(),
            Some("sync the other team's code")
        );
        assert_eq!(newest_prompt(b"{\"type\":\"user\"}\n", true), None);
        let long = format!(
            r#"{{"type":"last-prompt","lastPrompt":"{}"}}"#,
            "长".repeat(LONGEST + 10)
        );
        assert_eq!(
            newest_prompt(long.as_bytes(), true).map(|prompt| prompt.chars().count()),
            Some(LONGEST)
        );
    }

    #[test]
    fn a_message_sent_while_claude_works_outranks_the_stale_last_prompt_written_after_it() {
        let tail = [
            r#"{"type":"user","origin":{"kind":"human"},"promptSource":"typed","message":{"role":"user","content":"can ctrl tab switch agents"}}"#,
            r#"{"type":"last-prompt","lastPrompt":"can ctrl tab switch agents"}"#,
            r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"make the switcher prettier","origin":{"kind":"human"}}}"#,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"said by a \"human\" tool"}]}}"#,
            r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"from a hook","origin":{"kind":"hook"}}}"#,
            r#"{"type":"last-prompt","lastPrompt":"can ctrl tab switch agents"}"#,
        ]
        .join("\n");
        assert_eq!(
            newest_prompt(tail.as_bytes(), true).as_deref(),
            Some("make the switcher prettier")
        );
        let typed = [
            r#"{"type":"attachment","attachment":{"type":"queued_command","prompt":"older aside","origin":{"kind":"human"}}}"#,
            r#"{"type":"user","origin":{"kind":"human"},"message":{"content":[{"type":"image"},{"type":"text","text":"look at  this"}]}}"#,
            r#"{"type":"last-prompt","lastPrompt":"look at this"}"#,
        ]
        .join("\n");
        assert_eq!(
            newest_prompt(typed.as_bytes(), true).as_deref(),
            Some("look at this")
        );
    }

    #[test]
    fn only_claude_code_itself_names_its_terminal() {
        let launch = |executable: &str, arguments: &[&str], session: Option<&str>| Launch {
            executable: executable.to_owned(),
            arguments: arguments.iter().map(|&part| part.to_owned()).collect(),
            environment: ["PATH=/usr/bin".to_owned()]
                .into_iter()
                .chain(session.map(|id| format!("MUXY_SESSION_ID={id}")))
                .collect(),
        };
        let terminal = SessionId::new(4242);
        assert_eq!(
            claude_terminal(&launch(
                "/Users/me/.local/share/claude/versions/2.1.332",
                &["/Users/me/.local/bin/claude"],
                Some("4242"),
            )),
            terminal
        );
        assert_eq!(
            claude_terminal(&launch(
                "/usr/local/bin/node",
                &["node", "/lib/node_modules/@anthropic-ai/claude-code/cli.js"],
                Some("4242"),
            )),
            terminal
        );
        assert_eq!(
            claude_terminal(&launch(
                "/bin/zsh",
                &[
                    "/bin/zsh",
                    "-c",
                    "source /Users/me/.claude/shell-snapshots/a.sh && ls"
                ],
                Some("4242"),
            )),
            None,
            "a shell Claude Code starts shares its terminal"
        );
        assert_eq!(
            claude_terminal(&launch("/Users/me/.local/bin/claude", &["claude"], None)),
            None
        );
    }

    #[test]
    fn a_terminal_finds_the_last_prompt_of_the_claude_code_running_in_it() {
        let home = tempfile::tempdir().expect("home");
        let sessions = home.path().join(".claude/sessions");
        let folder = home.path().join(".claude/projects/-work-my-app-v2");
        std::fs::create_dir_all(&sessions).expect("sessions");
        std::fs::create_dir_all(&folder).expect("folder");
        for (pid, id, kind) in [
            (1, "abc-1", "interactive"),
            (2, "abc-2", "interactive"),
            (3, "abc-3", "print"),
            (4, "../../secrets", "interactive"),
        ] {
            std::fs::write(
                sessions.join(format!("{pid}.json")),
                format!(
                    r#"{{"pid":{pid},"sessionId":"{id}","cwd":"/work/my app.v2","kind":"{kind}"}}"#
                ),
            )
            .expect("record");
            if !id.contains('/') {
                std::fs::write(
                    folder.join(format!("{id}.jsonl")),
                    format!(r#"{{"type":"last-prompt","lastPrompt":"asked {id}"}}"#),
                )
                .expect("transcript");
            }
        }
        std::fs::write(sessions.join("1.abc.key"), "not a record").expect("key");
        let id = |value| SessionId::new(value).expect("session");
        let terminals = HashMap::from([(1, id(41)), (3, id(43)), (4, id(44))]);
        let prompts = prompts_by(home.path(), &[id(41), id(42), id(43), id(44)], |pid| {
            terminals.get(&pid).copied()
        });
        assert_eq!(
            prompts,
            HashMap::from([(id(41), "asked abc-1".to_owned())]),
            "a process outside these terminals, a one-shot run, and a record \
             naming a path outside Claude's folder give no prompt"
        );
        assert!(
            prompts_by(home.path(), &[], |_| Some(id(41))).is_empty(),
            "no terminals ask for nothing"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_process_reads_back_how_it_was_launched() {
        let launch = launch_of(i32::try_from(std::process::id()).expect("pid")).expect("launch");
        assert_eq!(
            launch.arguments.first(),
            std::env::args().next().as_ref(),
            "the first argument follows the executable and its padding"
        );
        let path = std::env::var("PATH").expect("PATH");
        assert!(
            launch.environment.contains(&format!("PATH={path}")),
            "the environment follows the arguments"
        );
    }
}
