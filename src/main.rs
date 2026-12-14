use std::env;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use fast_resume::adapters::all_adapters;
use fast_resume::config::{VERSION, index_dir, is_agent};
use fast_resume::index::SessionIndex;
use fast_resume::model::YoloPolicy;
use fast_resume::output::{
    DEFAULT_LIST_LIMIT, print_session_preview, print_sessions_json, print_sessions_table,
    write_pick_json,
};
use fast_resume::search::SearchEngine;
use fast_resume::stats::print_stats;
use fast_resume::tui::{ThemeMode, TuiExit, run_tui};

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum ImageProtocolArg {
    Auto,
    Kitty,
    Sixel,
    Iterm2,
}

#[derive(Copy, Clone, Debug, Eq, PartialEq, ValueEnum)]
enum ThemeArg {
    Auto,
    Dark,
    Light,
}

#[derive(Debug, Parser)]
#[command(name = "fr", version = VERSION, about = "Search and resume coding agent sessions")]
struct Args {
    /// Search query.
    query: Option<String>,

    /// Filter by agent.
    #[arg(short, long, value_parser = validate_agent)]
    agent: Option<String>,

    /// Filter by directory substring.
    #[arg(short, long)]
    directory: Option<String>,

    /// List sessions to stdout instead of opening the TUI.
    #[arg(long = "list", visible_alias = "no-tui")]
    list_only: bool,

    /// Output a stable JSON session list instead of opening the TUI.
    #[arg(long, conflicts_with = "stats")]
    json: bool,

    /// Print one exact indexed conversation without refreshing source stores.
    #[arg(
        long,
        value_name = "ID",
        requires = "agent",
        conflicts_with_all = [
            "query", "directory", "json", "list_only", "stats", "rebuild", "pick",
            "agent_context", "limit", "offset", "all"
        ]
    )]
    preview: Option<String>,

    /// Maximum sessions to return in list or JSON output.
    #[arg(long, value_parser = parse_positive_usize, conflicts_with = "all")]
    limit: Option<usize>,

    /// Skip this many matching sessions in list or JSON output.
    #[arg(long)]
    offset: Option<usize>,

    /// Return all matching sessions from the requested offset.
    #[arg(long)]
    all: bool,

    /// Serve the existing index without scanning for session changes.
    #[arg(long)]
    no_refresh: bool,

    /// Force a fresh session scan and rebuild the Tantivy index.
    #[arg(long)]
    rebuild: bool,

    /// Show index/session statistics.
    #[arg(long)]
    stats: bool,

    /// Print concise instructions for coding agents.
    #[arg(long)]
    agent_context: bool,

    /// Resume sessions with auto-approve/skip-permissions flags where supported.
    #[arg(long)]
    yolo: bool,

    /// Never resume with auto-approve/skip-permissions flags, not even a session
    /// recorded in yolo mode, and skip the TUI's yolo prompt.
    #[arg(long, conflicts_with = "yolo")]
    no_yolo: bool,

    /// Write the session chosen in the TUI as JSON to FILE instead of
    /// resuming it; a cancelled pick writes a null session.
    #[arg(
        long,
        value_name = "FILE",
        conflicts_with_all = ["json", "list_only", "stats", "rebuild"]
    )]
    pick: Option<PathBuf>,

    /// Retained as a hidden no-op for compatibility with the Python CLI.
    #[arg(long = "no-version-check", hide = true)]
    _no_version_check: bool,

    /// Select a TUI color theme.
    #[arg(
        long,
        value_enum,
        env = "FAST_RESUME_THEME",
        default_value_t = ThemeArg::Auto
    )]
    theme: ThemeArg,

    /// Render agent PNGs in the preview pane (enabled by default when supported).
    #[arg(long)]
    images: bool,

    /// Disable agent PNGs in the TUI.
    #[arg(long, conflicts_with = "images")]
    no_images: bool,

    /// Force a terminal image protocol for --images.
    #[arg(long, value_enum, default_value_t = ImageProtocolArg::Auto)]
    image_protocol: ImageProtocolArg,

    /// Additional read-only Tantivy indexes to search alongside the local store,
    /// formatted as ORIGIN=PATH (repeatable).
    #[arg(long = "extra-index", value_name = "ORIGIN=PATH")]
    extra_indexes: Vec<String>,
}

fn parse_extra_indexes(raw: &[String]) -> Result<Vec<(String, PathBuf)>> {
    raw.iter()
        .map(|entry| {
            let (origin, path) = entry
                .split_once('=')
                .with_context(|| format!("--extra-index must be ORIGIN=PATH, got {entry:?}"))?;
            if origin.is_empty() || path.is_empty() {
                bail!("--extra-index requires non-empty ORIGIN and PATH, got {entry:?}");
            }
            Ok((origin.to_string(), PathBuf::from(path)))
        })
        .collect()
}

fn main() -> Result<()> {
    let args = Args::parse();
    if args.agent_context {
        print!("{}", include_str!("../skills/fast-resume/SKILL.md"));
        return Ok(());
    }
    validate_pagination_args(&args)?;
    if let Some(id) = args.preview.as_deref() {
        let agent = args
            .agent
            .as_deref()
            .context("--preview requires --agent")?;
        let index = SessionIndex::open_default()?;
        let session = index
            .get_session(agent, id)?
            .with_context(|| format!("no indexed {agent} session with ID {id:?}"))?;
        return print_session_preview(&session);
    }
    let query = args.query.clone().unwrap_or_default();

    if args.rebuild {
        let start = Instant::now();
        let index = SessionIndex::open_default()?;
        let sessions = SessionIndex::scan_all_sessions();
        let summary = index
            .rebuild(sessions)
            .context("failed to rebuild Tantivy index")?;
        eprintln!(
            "Indexed {} sessions in {:.1}ms ({})",
            summary.sessions,
            start.elapsed().as_secs_f64() * 1000.0,
            index_dir().display()
        );
        if !args.list_only && !args.json && query.is_empty() && !args.stats {
            return Ok(());
        }
    }

    if args.stats {
        let index = refreshed_index(args.no_refresh)?;
        let stats = index.stats_for(args.agent.as_deref(), args.directory.as_deref())?;
        if stats.total_sessions == 0 {
            println!("No sessions indexed.");
            return Ok(());
        }
        let raw_stats: Vec<_> = all_adapters()
            .into_iter()
            .filter(|adapter| {
                args.agent
                    .as_deref()
                    .is_none_or(|agent| adapter.name() == agent)
            })
            .map(|adapter| adapter.raw_stats())
            .collect();
        print_stats(&stats, &raw_stats);
        return Ok(());
    }

    let extra_indexes = parse_extra_indexes(&args.extra_indexes)?;

    if args.list_only || args.json {
        let index = refreshed_index(args.no_refresh)?;
        let extras = extra_indexes
            .iter()
            .filter_map(|(origin, path)| {
                SessionIndex::open(path.clone())
                    .ok()
                    .map(|idx| (origin.clone(), idx))
            })
            .collect();
        let engine = SearchEngine::from_index_with_extras(index, extras);
        let total = engine
            .count_result(&query, args.agent.as_deref(), args.directory.as_deref())
            .context("search failed")?;
        let offset = args.offset.unwrap_or(0);
        let limit = if args.all {
            total.saturating_sub(offset)
        } else {
            args.limit.unwrap_or(DEFAULT_LIST_LIMIT)
        };
        let results = engine
            .search_result_with_offset(
                &query,
                args.agent.as_deref(),
                args.directory.as_deref(),
                offset,
                limit,
            )
            .context("search failed")?;
        if args.json {
            print_sessions_json(&results, total, offset, limit, yolo_policy(&args))?;
        } else {
            print_sessions_table(&results, total, offset);
        }
        return Ok(());
    }

    let image_protocol = if args.no_images {
        None
    } else {
        Some(args.image_protocol.into())
    };

    let yolo = yolo_policy(&args);
    let exit = run_tui(
        query,
        args.agent,
        args.directory,
        yolo,
        image_protocol,
        args.theme.into(),
        &extra_indexes,
    )?;
    finish_tui(&mut ProcessExecBackend, exit, args.pick.as_deref())
}

/// Resume the chosen session, or with `--pick` hand it to the caller instead.
fn finish_tui(backend: &mut impl ExecBackend, exit: TuiExit, pick: Option<&Path>) -> Result<()> {
    match (exit, pick) {
        (TuiExit::Quit, None) => Ok(()),
        (TuiExit::Quit, Some(path)) => write_pick_json(path, None),
        (
            TuiExit::Resume {
                command, session, ..
            },
            Some(path),
        ) => write_pick_json(path, Some((&session, command))),
        (
            TuiExit::Resume {
                command, directory, ..
            },
            None,
        ) => exec_resume_with(backend, command, directory),
    }
}

impl From<ThemeArg> for ThemeMode {
    fn from(value: ThemeArg) -> Self {
        match value {
            ThemeArg::Auto => Self::Auto,
            ThemeArg::Dark => Self::Dark,
            ThemeArg::Light => Self::Light,
        }
    }
}

impl From<ImageProtocolArg> for fast_resume::tui::ImageProtocol {
    fn from(value: ImageProtocolArg) -> Self {
        match value {
            ImageProtocolArg::Auto => Self::Auto,
            ImageProtocolArg::Kitty => Self::Kitty,
            ImageProtocolArg::Sixel => Self::Sixel,
            ImageProtocolArg::Iterm2 => Self::Iterm2,
        }
    }
}

fn validate_agent(value: &str) -> std::result::Result<String, String> {
    if is_agent(value) {
        Ok(value.to_string())
    } else {
        Err(format!("unknown agent: {value}"))
    }
}

fn parse_positive_usize(value: &str) -> std::result::Result<usize, String> {
    let value = value
        .parse::<usize>()
        .map_err(|_| "must be a positive integer".to_string())?;
    if value == 0 {
        return Err("must be greater than zero".to_string());
    }
    Ok(value)
}

fn validate_pagination_args(args: &Args) -> Result<()> {
    if (args.limit.is_some() || args.offset.is_some() || args.all) && !(args.json || args.list_only)
    {
        bail!("--limit, --offset, and --all require --json, --list, or --no-tui");
    }
    if args.no_refresh && !(args.json || args.list_only || args.stats || args.preview.is_some()) {
        bail!("--no-refresh requires --json, --list, --no-tui, --stats, or --preview");
    }
    Ok(())
}

/// The policy `--yolo` and `--no-yolo` select; clap refuses both at once.
fn yolo_policy(args: &Args) -> YoloPolicy {
    match (args.yolo, args.no_yolo) {
        (true, _) => YoloPolicy::Always,
        (_, true) => YoloPolicy::Never,
        _ => YoloPolicy::Ask,
    }
}

fn refreshed_index(no_refresh: bool) -> Result<SessionIndex> {
    let index = SessionIndex::open_default()?;
    if no_refresh {
        return Ok(index);
    }
    index.refresh_incremental_notify(|| {
        eprintln!(
            "Waiting for another fr process to finish refreshing; pass --no-refresh to search the current index."
        );
    })?;
    Ok(index)
}

trait ExecBackend {
    fn set_current_dir(&mut self, directory: &str) -> io::Result<()>;
    fn exec(&mut self, command: &[String]) -> io::Error;
}

struct ProcessExecBackend;

impl ExecBackend for ProcessExecBackend {
    fn set_current_dir(&mut self, directory: &str) -> io::Result<()> {
        env::set_current_dir(directory)
    }

    fn exec(&mut self, command: &[String]) -> io::Error {
        Command::new(&command[0]).args(&command[1..]).exec()
    }
}

fn exec_resume_with(
    backend: &mut impl ExecBackend,
    command: Vec<String>,
    directory: String,
) -> Result<()> {
    if command.is_empty() {
        bail!("selected session has no resume command");
    }
    if !directory.is_empty() {
        backend
            .set_current_dir(&directory)
            .with_context(|| format!("failed to change directory to {directory}"))?;
    }

    let err = backend.exec(&command);
    Err(err).with_context(|| format!("failed to exec {}", command[0]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct RecordingExec {
        directories: Vec<String>,
        commands: Vec<Vec<String>>,
    }

    impl ExecBackend for RecordingExec {
        fn set_current_dir(&mut self, directory: &str) -> io::Result<()> {
            self.directories.push(directory.to_string());
            Ok(())
        }

        fn exec(&mut self, command: &[String]) -> io::Error {
            self.commands.push(command.to_vec());
            io::Error::new(io::ErrorKind::NotFound, "missing command")
        }
    }

    #[test]
    fn exec_resume_hands_off_directory_and_command() {
        let mut backend = RecordingExec::default();

        let error = exec_resume_with(
            &mut backend,
            vec![
                "codex".to_string(),
                "resume".to_string(),
                "session-1".to_string(),
            ],
            "/repo/backend".to_string(),
        )
        .unwrap_err();

        assert_eq!(backend.directories, vec!["/repo/backend"]);
        assert_eq!(
            backend.commands,
            vec![vec![
                "codex".to_string(),
                "resume".to_string(),
                "session-1".to_string()
            ]]
        );
        assert!(error.to_string().contains("failed to exec codex"));
    }

    #[test]
    fn exec_resume_skips_empty_directory_and_rejects_empty_command() {
        let mut backend = RecordingExec::default();

        let error =
            exec_resume_with(&mut backend, vec!["code".to_string()], String::new()).unwrap_err();

        assert!(backend.directories.is_empty());
        assert_eq!(backend.commands, vec![vec!["code".to_string()]]);
        assert!(error.to_string().contains("failed to exec code"));

        let mut backend = RecordingExec::default();
        let error = exec_resume_with(&mut backend, Vec::new(), "/repo".to_string()).unwrap_err();
        assert!(backend.directories.is_empty());
        assert!(backend.commands.is_empty());
        assert!(error.to_string().contains("no resume command"));
    }

    fn picked_exit(name: &str) -> TuiExit {
        let mut session = fast_resume::model::Session::new(
            "abc",
            "codex",
            "Title",
            "/repo",
            chrono::Local::now(),
            "content",
            1,
        );
        session.name = name.to_string();
        TuiExit::Resume {
            command: vec!["codex".to_string(), "resume".to_string(), "abc".to_string()],
            directory: "/repo".to_string(),
            session: Box::new(session),
        }
    }

    fn read_pick(path: &Path) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn pick_writes_the_chosen_session_instead_of_resuming() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pick.json");
        let mut backend = RecordingExec::default();

        finish_tui(&mut backend, picked_exit("task/subtask"), Some(&path)).unwrap();

        assert!(backend.commands.is_empty());
        let pick = read_pick(&path);
        assert_eq!(pick["session"]["name"], "task/subtask");
        assert_eq!(pick["session"]["directory"], "/repo");
        assert_eq!(
            pick["session"]["resume_command"],
            serde_json::json!(["codex", "resume", "abc"])
        );
    }

    #[test]
    fn cancelled_pick_writes_a_null_session() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pick.json");
        let mut backend = RecordingExec::default();

        finish_tui(&mut backend, TuiExit::Quit, Some(&path)).unwrap();

        assert!(read_pick(&path)["session"].is_null());
    }

    #[test]
    fn resume_without_pick_hands_off_to_the_agent() {
        let mut backend = RecordingExec::default();

        let error = finish_tui(&mut backend, picked_exit("task/subtask"), None).unwrap_err();

        assert_eq!(backend.directories, vec!["/repo"]);
        assert!(error.to_string().contains("failed to exec codex"));
    }

    #[test]
    fn pick_conflicts_with_non_interactive_modes() {
        for flag in ["--json", "--list", "--stats", "--rebuild"] {
            let parsed = Args::try_parse_from(["fr", "--pick", "out.json", flag]);
            assert!(parsed.is_err(), "--pick should conflict with {flag}");
        }
    }

    #[test]
    fn accepts_legacy_no_version_check_flag() {
        let args = Args::try_parse_from(["fr", "--no-version-check", "--list"]).unwrap();

        assert!(args._no_version_check);
        assert!(args.list_only);
    }

    #[test]
    fn accepts_explicit_tui_theme() {
        let args = Args::try_parse_from(["fr", "--theme", "light"]).unwrap();

        assert_eq!(args.theme, ThemeArg::Light);
    }
}
