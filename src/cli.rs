//! Runs one `claude` process and exchanges newline-delimited JSON with it.

use crate::image::Picture;
use serde_json::{Value, json};
use std::ffi::c_void;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::{io, mem, ptr, thread};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};

pub enum Event {
    Message(Value),
    /// The process closed its output; carries whatever it wrote to stderr.
    Exited(String),
}

pub struct Cli {
    pub events: Receiver<Event>,
    stdin: ChildStdin,
    child: Child,
    job: Job,
    next_id: u32,
}

impl Cli {
    /// `wake` runs on the reader thread after each event, so the UI can sleep while idle.
    /// `mode` is required because the user's own default may be to skip permission prompts.
    pub fn spawn(
        exe: &Path,
        cwd: &Path,
        mode: &str,
        extra_args: &[&str],
        wake: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        Self::spawn_with(exe, cwd, mode, extra_args, wake, |_| {})
    }

    fn spawn_with(
        exe: &Path,
        cwd: &Path,
        mode: &str,
        extra_args: &[&str],
        wake: impl Fn() + Send + 'static,
        configure: impl FnOnce(&mut Command),
    ) -> io::Result<Self> {
        let job = Job::new()?;
        let mut command = Command::new(exe);
        command
            .args(["-p", "--verbose", "--include-partial-messages"])
            .args([
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
            ])
            .args(["--permission-prompt-tool", "stdio"])
            .args(["--permission-mode", mode])
            .args(extra_args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW);
        configure(&mut command);
        let mut child = command.spawn()?;
        // shortcut: a child the CLI starts before this line escapes the job; spawn suspended if that ever shows up.
        if let Err(e) = job.add(&child) {
            let _ = child.kill();
            return Err(e);
        }

        let stdin = child.stdin.take().expect("stdin is piped");
        let stdout = child.stdout.take().expect("stdout is piped");
        let mut stderr = child.stderr.take().expect("stderr is piped");
        let errors = thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        });

        let (tx, events) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                // Lines that are not JSON are stray logging, not protocol.
                let Ok(message) = serde_json::from_str(&line) else {
                    continue;
                };
                if tx.send(Event::Message(message)).is_err() {
                    return;
                }
                wake();
            }
            let _ = tx.send(Event::Exited(errors.join().unwrap_or_default()));
            wake();
        });

        let mut cli = Self {
            events,
            stdin,
            child,
            job,
            next_id: 0,
        };
        cli.control(json!({"subtype": "initialize"}))?;
        Ok(cli)
    }

    pub fn send(&mut self, message: &Value) -> io::Result<()> {
        writeln!(self.stdin, "{message}")?;
        self.stdin.flush()
    }

    pub fn prompt(&mut self, text: &str, images: &[Picture]) -> io::Result<()> {
        let image = |p: &Picture| {
            let source = json!({"type": "base64", "media_type": "image/png", "data": p.png});
            json!({"type": "image", "source": source})
        };
        let mut content: Vec<_> = images.iter().map(image).collect();
        if !text.trim().is_empty() {
            content.push(json!({"type": "text", "text": text}));
        }
        // Slash commands are only recognised in plain text.
        let content = if images.is_empty() {
            json!(text)
        } else {
            json!(content)
        };
        self.send(&json!({"type": "user", "message": {"role": "user", "content": content}}))
    }

    pub fn set_mode(&mut self, mode: &str) -> io::Result<()> {
        self.control(json!({"subtype": "set_permission_mode", "mode": mode}))
    }

    pub fn set_model(&mut self, model: &str) -> io::Result<()> {
        self.control(json!({"subtype": "set_model", "model": model}))
    }

    /// The CLI accepts any level, so ask what it made of this one.
    pub fn set_effort(&mut self, level: &str) -> io::Result<()> {
        let settings = json!({"effortLevel": level});
        self.control(json!({"subtype": "apply_flag_settings", "settings": settings}))?;
        self.ask_settings()
    }

    pub fn ask_settings(&mut self) -> io::Result<()> {
        self.control(json!({"subtype": "get_settings"}))
    }

    pub fn interrupt(&mut self) -> io::Result<()> {
        self.control(json!({"subtype": "interrupt"}))
    }

    fn control(&mut self, request: Value) -> io::Result<()> {
        self.next_id += 1;
        let id = format!("app-{}", self.next_id);
        self.send(&json!({"type": "control_request", "request_id": id, "request": request}))
    }
}

impl Drop for Cli {
    /// Ends the CLI and everything it started, MCP servers included.
    fn drop(&mut self) {
        self.job.terminate();
        let _ = self.child.wait();
    }
}

/// Finds a real `claude.exe`. The npm `claude.cmd` wrapper is skipped because it adds a `cmd.exe`.
pub fn find_claude() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    // Its installer puts it here, which is not on PATH until the next sign-in.
    let home = std::env::home_dir().map(|h| h.join(r".local\bin"));
    std::env::split_paths(&path)
        .chain(home)
        .flat_map(|dir| {
            [
                dir.join("claude.exe"),
                dir.join(r"node_modules\@anthropic-ai\claude-code\bin\claude.exe"),
            ]
        })
        .find(|exe| exe.is_file())
}

pub fn is_running(pid: u32) -> bool {
    // SAFETY: the handle is checked before use and closed once.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return false;
        }
        let running = WaitForSingleObject(process, 0) == WAIT_TIMEOUT;
        CloseHandle(process);
        running
    }
}

/// A Windows job object. Windows kills its processes when the handle closes, even if this app crashes.
struct Job(HANDLE);

impl Job {
    fn new() -> io::Result<Self> {
        // SAFETY: null arguments ask for an unnamed job with default security.
        let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = Self(handle);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: the pointer and size describe `limits`, the type this class expects.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast::<c_void>(),
                mem::size_of_val(&limits) as u32,
            )
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(job)
        }
    }

    fn add(&self, child: &Child) -> io::Result<()> {
        // SAFETY: both handles are open for the duration of the call.
        let ok = unsafe { AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE) };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    fn terminate(&self) {
        // SAFETY: the job handle is open until `self` drops.
        unsafe { TerminateJobObject(self.0, 1) };
    }

    #[cfg(test)]
    fn active_processes(&self) -> u32 {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: the pointer and size describe `info`, the type this class expects.
        let ok = unsafe {
            QueryInformationJobObject(
                self.0,
                JobObjectBasicAccountingInformation,
                (&raw mut info).cast::<c_void>(),
                mem::size_of_val(&info) as u32,
                ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        info.ActiveProcesses
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: the handle was created by `new` and is closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

/// These start the real CLI: `cargo test --release -- --ignored`. All but `cleanup` need a login and use a little quota.
#[cfg(test)]
mod live {
    use super::*;
    use crate::chat::Chat;
    use std::time::{Duration, Instant};

    const ISOLATED: &[&str] = &[
        "--model",
        "haiku",
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--no-session-persistence",
    ];

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nimblet-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Feeds events to `chat` until `done`, sending any automatic replies.
    fn pump(cli: &mut Cli, chat: &mut Chat, what: &str, done: impl Fn(&Chat) -> bool) {
        let end = Instant::now() + Duration::from_secs(50);
        while !done(chat) {
            let left = end.saturating_duration_since(Instant::now());
            match cli.events.recv_timeout(left) {
                Ok(Event::Message(m)) => {
                    if let Some(reply) = chat.apply(&m) {
                        cli.send(&reply).unwrap();
                    }
                }
                Ok(Event::Exited(e)) => {
                    panic!("CLI exited waiting for {what}: {e}\n{:?}", chat.items)
                }
                Err(_) => panic!("timed out waiting for {what}: {:?}", chat.items),
            }
        }
    }

    fn write_request(name: &str) -> (Cli, Chat, PathBuf) {
        let dir = folder(name);
        let mut cli =
            Cli::spawn(&find_claude().unwrap(), &dir, "default", ISOLATED, || {}).unwrap();
        let mut chat = Chat::default();
        let text = "Use the Write tool once to create probe.txt here containing exactly: ok. If refused, do not retry.";
        chat.user(text, 0);
        cli.prompt(text, &[]).unwrap();
        pump(&mut cli, &mut chat, "a permission request", |c| {
            !c.pending.is_empty() || c.busy.is_none()
        });
        assert_eq!(chat.pending.len(), 1, "{:?}", chat.items);
        assert!(
            !dir.join("probe.txt").exists(),
            "nothing may be written before the answer"
        );
        (cli, chat, dir)
    }

    #[test]
    #[ignore]
    fn allow_writes_the_file() {
        let (mut cli, mut chat, dir) = write_request("allow");
        cli.send(&chat.answer(true).unwrap()).unwrap();
        pump(&mut cli, &mut chat, "the turn to end", |c| c.busy.is_none());
        assert_eq!(
            std::fs::read_to_string(dir.join("probe.txt"))
                .unwrap()
                .trim(),
            "ok"
        );
    }

    #[test]
    #[ignore]
    fn deny_writes_nothing() {
        let (mut cli, mut chat, dir) = write_request("deny");
        cli.send(&chat.answer(false).unwrap()).unwrap();
        pump(&mut cli, &mut chat, "the turn to end", |c| {
            c.busy.is_none() || !c.pending.is_empty()
        });
        assert!(!dir.join("probe.txt").exists());
    }

    #[test]
    #[ignore]
    fn stop_ends_the_turn_and_the_session_survives() {
        let mut cli = Cli::spawn(
            &find_claude().unwrap(),
            &folder("stop"),
            "default",
            ISOLATED,
            || {},
        )
        .unwrap();
        let mut chat = Chat::default();
        let text = "Count from 1 to 2000 in words, one per line. Do not use tools.";
        chat.user(text, 0);
        cli.prompt(text, &[]).unwrap();
        pump(&mut cli, &mut chat, "streamed text", |c| {
            c.streaming() || c.busy.is_none()
        });
        assert!(chat.busy.is_some(), "{:?}", chat.items);
        let stopped = Instant::now();
        cli.interrupt().unwrap();
        pump(&mut cli, &mut chat, "the turn to stop", |c| {
            c.busy.is_none()
        });
        assert!(
            stopped.elapsed() < Duration::from_secs(10),
            "took {:?}",
            stopped.elapsed()
        );

        let before = chat.items.len();
        chat.user("Reply with the single word: ready", 0);
        cli.prompt("Reply with the single word: ready", &[])
            .unwrap();
        pump(&mut cli, &mut chat, "a second reply", |c| c.busy.is_none());
        let reply = format!("{:?}", &chat.items[before + 1..]).to_lowercase();
        assert!(reply.contains("ready"), "{reply}");
    }

    #[test]
    #[ignore]
    fn a_question_gets_its_answer() {
        let mut cli = Cli::spawn(
            &find_claude().unwrap(),
            &folder("question"),
            "default",
            ISOLATED,
            || {},
        )
        .unwrap();
        let mut chat = Chat::default();
        let text = "Use the AskUserQuestion tool to ask my favourite colour (Red or Blue). Then reply with only my answer.";
        chat.user(text, 0);
        cli.prompt(text, &[]).unwrap();
        pump(&mut cli, &mut chat, "a question", |c| {
            !c.pending.is_empty() || c.busy.is_none()
        });
        let questions = chat.pending[0].questions().expect("a question");
        let answers = [(questions[0].text.clone(), "Blue".into())];
        let reply = chat.answer_questions(answers.into_iter().collect());
        cli.send(&reply.unwrap()).unwrap();
        pump(&mut cli, &mut chat, "the reply", |c| c.busy.is_none());
        let last = format!("{:?}", chat.items.last());
        assert!(last.contains("Blue"), "{last}");
    }

    #[test]
    #[ignore]
    fn a_missing_login_is_recognised() {
        let dir = folder("login");
        let config = dir.join("config");
        std::fs::create_dir_all(&config).unwrap();
        let mut cli = Cli::spawn_with(
            &find_claude().unwrap(),
            &dir,
            "default",
            ISOLATED,
            || {},
            |c| {
                c.env("CLAUDE_CONFIG_DIR", &config);
            },
        )
        .unwrap();
        let mut chat = Chat::default();
        chat.user("hi", 0);
        cli.prompt("hi", &[]).unwrap();
        pump(&mut cli, &mut chat, "the failure", |c| c.busy.is_none());
        assert!(
            chat.items.contains(&crate::chat::Item::Login),
            "{:?}",
            chat.items
        );
    }

    #[test]
    #[ignore]
    fn a_conversation_survives_a_restart() {
        let dir = folder("resume");
        let args = &ISOLATED[..ISOLATED.len() - 1]; // This one has to be saved.
        let mut cli = Cli::spawn(&find_claude().unwrap(), &dir, "default", args, || {}).unwrap();
        let mut chat = Chat::default();
        chat.user("Remember the word pineapple. Reply ok.", 0);
        cli.prompt("Remember the word pineapple. Reply ok.", &[])
            .unwrap();
        pump(&mut cli, &mut chat, "the first reply", |c| c.busy.is_none());
        drop(cli);

        let id = chat.session.clone().expect("a session id");
        let args = [args, &["--resume", &id]].concat();
        let mut cli = Cli::spawn(&find_claude().unwrap(), &dir, "default", &args, || {}).unwrap();
        chat.user("Which word? Reply with only it.", 0);
        cli.prompt("Which word? Reply with only it.", &[]).unwrap();
        pump(&mut cli, &mut chat, "the second reply", |c| {
            c.busy.is_none()
        });
        let last = format!("{:?}", chat.items.last()).to_lowercase();
        drop(cli);
        crate::history::forget(&dir);
        assert!(last.contains("pineapple"), "{last}");
    }

    #[test]
    #[ignore]
    fn cleanup_ends_mcp_servers_too() {
        // Uses the real user configuration, so its MCP servers start.
        let cli = Cli::spawn(
            &find_claude().unwrap(),
            &folder("cleanup"),
            "default",
            &[],
            || {},
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(40);
        // The CLI and one MCP server, each with its console host.
        while cli.job.active_processes() < 4 {
            assert!(Instant::now() < end, "no MCP server started");
            thread::sleep(Duration::from_millis(100));
        }
        cli.job.terminate();
        let end = Instant::now() + Duration::from_secs(5);
        while cli.job.active_processes() > 0 {
            assert!(Instant::now() < end, "{} left", cli.job.active_processes());
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    #[ignore]
    fn pictures_modes_and_models_are_understood() {
        let dir = folder("picture");
        let mut cli =
            Cli::spawn(&find_claude().unwrap(), &dir, "default", ISOLATED, || {}).unwrap();
        let mut chat = Chat::default();
        cli.set_mode("plan").unwrap();
        cli.set_model("sonnet").unwrap();
        pump(&mut cli, &mut chat, "the new mode and model", |c| {
            c.mode() == "plan" && c.model.contains("sonnet")
        });
        for level in ["low", "high"] {
            cli.set_effort(level).unwrap();
            pump(&mut cli, &mut chat, "the new effort", |c| c.effort == level);
        }
        cli.set_model("haiku").unwrap();
        cli.set_mode("default").unwrap();
        let red = eframe::egui::ColorImage::filled([64, 64], eframe::egui::Color32::RED);
        let text = "What colour is this picture? One word.";
        chat.user(text, 1);
        cli.prompt(text, &[Picture::new(&red).unwrap()]).unwrap();
        pump(&mut cli, &mut chat, "the colour", |c| c.busy.is_none());
        let last = format!("{:?}", chat.items.last()).to_lowercase();
        assert!(last.contains("red"), "{last}");
        assert!(chat.model.contains("haiku") && chat.mode() == "default");
    }
}
