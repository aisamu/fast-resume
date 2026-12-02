use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use tempfile::TempDir;

fn run_fr(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fr"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .output()
        .unwrap()
}

fn assert_success(output: Output) -> (String, String) {
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        output.status.success(),
        "fr failed with {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        stdout,
        stderr
    );
    (stdout, stderr)
}

fn assert_failure(output: Output) -> (String, String) {
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        !output.status.success(),
        "fr unexpectedly succeeded\nstdout:\n{}\nstderr:\n{}",
        stdout,
        stderr
    );
    (stdout, stderr)
}

fn run_fr_with_env(home: &Path, args: &[&str], vars: &[(&str, &OsStr)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fr"));
    command.args(args).env_clear().env("HOME", home);
    for (name, value) in vars {
        command.env(name, value);
    }
    command.output().unwrap()
}

fn json_session_ids(stdout: &str) -> Vec<String> {
    let output: Value = serde_json::from_str(stdout).unwrap();
    output["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|session| session["id"].as_str().unwrap().to_string())
        .collect()
}

fn write_codex_session(home: &Path, id: &str, directory: &str, prompt: &str) -> PathBuf {
    write_codex_session_in(&home.join(".codex"), id, directory, prompt)
}

fn write_codex_session_in(codex_home: &Path, id: &str, directory: &str, prompt: &str) -> PathBuf {
    let session_dir = codex_home.join("sessions/2026/06/28");
    fs::create_dir_all(&session_dir).unwrap();
    let session_file = session_dir.join(format!("rollout-2026-06-28T12-00-00-{id}.jsonl"));
    let rows = [
        json!({"type": "session_meta", "payload": {"id": id, "cwd": directory}}),
        json!({"type": "event_msg", "payload": {"type": "user_message", "message": prompt}}),
        json!({"type": "response_item", "payload": {"role": "assistant", "content": [{"text": "Done"}]}}),
    ];
    write_jsonl(&session_file, &rows);
    session_file
}

fn write_claude_session(home: &Path, id: &str, directory: &str, prompt: &str) -> PathBuf {
    write_claude_session_in(&home.join(".claude"), id, directory, prompt)
}

fn write_claude_session_in(claude_home: &Path, id: &str, directory: &str, prompt: &str) -> PathBuf {
    let session_dir = claude_home.join("projects/project");
    fs::create_dir_all(&session_dir).unwrap();
    let session_file = session_dir.join(format!("{id}.jsonl"));
    let rows = [
        json!({"type": "user", "cwd": directory, "message": {"content": prompt}}),
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Done"}]}}),
    ];
    write_jsonl(&session_file, &rows);
    session_file
}

fn write_pi_session(home: &Path, id: &str, directory: &str, prompt: &str) -> PathBuf {
    write_pi_lineage_session_in(&home.join(".pi/agent"), id, directory, prompt)
}

fn write_pi_lineage_session_in(
    agent_dir: &Path,
    id: &str,
    directory: &str,
    prompt: &str,
) -> PathBuf {
    let session_dir = agent_dir.join("sessions/--repo-pi--");
    fs::create_dir_all(&session_dir).unwrap();
    let session_file = session_dir.join(format!("2026-07-15T10-00-00-000Z_{id}.jsonl"));
    let rows = [
        json!({"type": "session", "version": 3, "id": id, "timestamp": "2026-07-15T10:00:00.000Z", "cwd": directory}),
        json!({"type": "message", "id": "a1", "parentId": null, "timestamp": "2026-07-15T10:00:01.000Z", "message": {"role": "user", "content": prompt}}),
        json!({"type": "message", "id": "a2", "parentId": "a1", "timestamp": "2026-07-15T10:00:02.000Z", "message": {"role": "assistant", "content": [{"type": "text", "text": "Done"}]}}),
    ];
    write_jsonl(&session_file, &rows);
    session_file
}

#[test]
fn preview_returns_only_the_exact_cached_agent_and_session() {
    let temp = TempDir::new().unwrap();
    let pi_root = temp.path().join("custom-pi");
    let omp_root = temp.path().join("custom-omp");
    let shared_id = "11111111-1111-4111-8111-111111111111";
    let second_id = "22222222-2222-4222-8222-222222222222";
    let name = "work/review";
    let conversations = [
        (
            &pi_root,
            "pi",
            shared_id,
            "Pi receipt investigation".to_string(),
        ),
        (
            &omp_root,
            "omp",
            shared_id,
            "OMP billing investigation".to_string(),
        ),
        (
            &omp_root,
            "omp",
            second_id,
            format!(
                "{}\nLate conversation distinction",
                "Shared opening paragraph. ".repeat(300)
            ),
        ),
    ];
    for (root, _, id, prompt) in &conversations {
        let file = write_pi_lineage_session_in(root, id, "/repo", prompt);
        let mut contents = fs::read_to_string(&file).unwrap();
        contents.push_str(&format!(
            "\n{}\n",
            json!({"type": "session_info", "name": name})
        ));
        fs::write(file, contents).unwrap();
    }
    let vars = [
        ("PI_CODING_AGENT_DIR", pi_root.as_os_str()),
        ("OMP_AGENT_DIR", omp_root.as_os_str()),
    ];
    assert_success(run_fr_with_env(temp.path(), &["--json", "--all"], &vars));
    // A preview reads the indexed snapshot, even when its sources disappear.
    fs::remove_dir_all(&pi_root).unwrap();
    fs::remove_dir_all(&omp_root).unwrap();
    for (_, agent, id, prompt) in &conversations {
        let output = run_fr_with_env(
            temp.path(),
            &["--preview", id, "--agent", agent, "--no-refresh"],
            &vars,
        );
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.contains(prompt));
        for (_, other_agent, other_id, other_prompt) in &conversations {
            if (agent, id) != (other_agent, other_id) {
                assert!(!stdout.contains(other_prompt));
            }
        }
    }
}

#[test]
fn preview_rejects_missing_partial_and_foreign_session_ids() {
    let temp = TempDir::new().unwrap();
    let omp_root = temp.path().join("custom-omp");
    let id = "33333333-3333-4333-8333-333333333333";
    write_pi_lineage_session_in(&omp_root, id, "/repo", "OMP-only conversation");
    let vars = [("OMP_AGENT_DIR", omp_root.as_os_str())];
    assert_success(run_fr_with_env(temp.path(), &["--json", "--all"], &vars));
    for arguments in [
        vec!["--preview", id, "--agent", "pi"],
        vec!["--preview", &id[..8], "--agent", "omp"],
        vec!["--preview", "missing", "--agent", "omp"],
        vec!["--preview", id],
    ] {
        let (stdout, _) = assert_failure(run_fr_with_env(temp.path(), &arguments, &vars));
        assert!(stdout.is_empty());
    }
}

#[test]
fn pi_and_omp_stores_keep_colliding_ids_distinct() {
    let temp = TempDir::new().unwrap();
    let pi_root = temp.path().join("custom-pi");
    let omp_root = temp.path().join("custom-omp");
    let shared_id = "11111111-1111-4111-8111-111111111111";
    let omp_only_id = "22222222-2222-4222-8222-222222222222";
    write_pi_lineage_session_in(&pi_root, shared_id, "/repo/pi", "Pi prompt");
    write_pi_lineage_session_in(&omp_root, shared_id, "/repo/omp", "OMP shared prompt");
    write_pi_lineage_session_in(&omp_root, omp_only_id, "/repo/omp", "OMP-only prompt");
    let vars = [
        ("PI_CODING_AGENT_DIR", pi_root.as_os_str()),
        ("OMP_AGENT_DIR", omp_root.as_os_str()),
    ];
    for args in [
        &["--json", "--all"][..],
        &["--json", "--all"][..],
        &["--json", "--all", "--no-refresh"][..],
    ] {
        let (stdout, _) = assert_success(run_fr_with_env(temp.path(), args, &vars));
        let output: Value = serde_json::from_str(&stdout).unwrap();
        let sessions = output["sessions"].as_array().unwrap();
        assert_eq!(sessions.len(), 3);
        let session = |agent: &str, id: &str| {
            sessions
                .iter()
                .find(|session| session["agent"] == agent && session["id"] == id)
                .unwrap()
        };
        assert_eq!(session("pi", shared_id)["directory"], "/repo/pi");
        assert_eq!(
            session("pi", shared_id)["resume_command"],
            json!(["pi", "--session", shared_id])
        );
        for id in [shared_id, omp_only_id] {
            assert_eq!(session("omp", id)["directory"], "/repo/omp");
            assert_eq!(
                session("omp", id)["resume_command"],
                json!(["omp", format!("--resume={id}")])
            );
        }
        assert!(
            !sessions
                .iter()
                .any(|session| session["agent"] == "pi" && session["id"] == omp_only_id)
        );
    }
}

#[test]
fn omp_default_store_is_independent_of_pi_native_configuration() {
    let temp = TempDir::new().unwrap();
    let pi_root = temp.path().join("custom-pi");
    let id = "33333333-3333-4333-8333-333333333333";
    write_pi_lineage_session_in(
        &temp.path().join(".omp/agent"),
        id,
        "/repo/omp",
        "OMP default prompt",
    );
    let (stdout, _) = assert_success(run_fr_with_env(
        temp.path(),
        &["--json", "--all"],
        &[("PI_CODING_AGENT_DIR", pi_root.as_os_str())],
    ));
    let output: Value = serde_json::from_str(&stdout).unwrap();
    let sessions = output["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["agent"], "omp");
    assert_eq!(sessions[0]["id"], id);
    assert_eq!(
        sessions[0]["resume_command"],
        json!(["omp", format!("--resume={id}")])
    );
}

fn write_new_agent_sessions(home: &Path) {
    let antigravity_id = "52d82992-7695-4d38-8d02-9747eecba839";
    let antigravity = home
        .join(".gemini/antigravity-cli/brain")
        .join(antigravity_id)
        .join(".system_generated/logs");
    fs::create_dir_all(&antigravity).unwrap();
    write_jsonl(
        &antigravity.join("transcript.jsonl"),
        &[
            json!({"source":"USER_EXPLICIT","type":"USER_INPUT","content":"<USER_REQUEST>Antigravity binary coverage</USER_REQUEST>"}),
        ],
    );

    let grok_id = "019edf9c-0000-7000-8000-000000000001";
    let grok = home.join(".grok/sessions/%2Frepo%2Fgrok").join(grok_id);
    fs::create_dir_all(&grok).unwrap();
    fs::write(
        grok.join("summary.json"),
        json!({"info":{"id":grok_id,"cwd":"/repo/grok"},"created_at":"2026-07-17T10:00:00Z"})
            .to_string(),
    )
    .unwrap();
    write_jsonl(
        &grok.join("updates.jsonl"),
        &[
            json!({"params":{"update":{"sessionUpdate":"user_message_chunk","content":{"text":"Grok binary coverage"}}}}),
        ],
    );

    let cursor = home.join(".cursor/chats/%2Frepo%2Fcursor/cursor123");
    fs::create_dir_all(&cursor).unwrap();
    let connection = rusqlite::Connection::open(cursor.join("store.db")).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE meta (key TEXT, value BLOB); CREATE TABLE blobs (key TEXT, value BLOB);",
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO blobs (key, value) VALUES (?1, ?2)",
            (
                "u1",
                json!({"role":"user","content":"Cursor binary coverage"}).to_string(),
            ),
        )
        .unwrap();
}

fn write_kimi_session(home: &Path, id: &str, directory: &str, prompt: &str) -> PathBuf {
    let session_dir = home.join(".kimi-code/sessions/--repo-kimi--").join(id);
    let wire_dir = session_dir.join("agents/main");
    fs::create_dir_all(&wire_dir).unwrap();
    fs::write(
        session_dir.join("state.json"),
        json!({
            "id": id,
            "title": prompt,
            "createdAt": 1784110800000i64,
            "updatedAt": 1784110801000i64
        })
        .to_string(),
    )
    .unwrap();
    let wire_file = wire_dir.join("wire.jsonl");
    write_jsonl(
        &wire_file,
        &[
            json!({"type": "metadata", "protocol_version": "1.4", "created_at": 1784110800000i64}),
            json!({"type": "context.append_message", "time": 1784110801000i64, "message": {"role": "user", "content": prompt, "origin": {"kind": "user"}}}),
        ],
    );
    write_jsonl(
        &home.join(".kimi-code/session_index.jsonl"),
        &[json!({
            "sessionId": id,
            "sessionDir": session_dir.to_string_lossy(),
            "workDir": directory
        })],
    );
    wire_file
}

fn write_jsonl(path: &Path, rows: &[Value]) {
    fs::write(
        path,
        rows.iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
}

#[test]
fn list_stats_and_rebuild_work_through_the_binary() {
    let temp = TempDir::new().unwrap();
    write_codex_session(
        temp.path(),
        "abc123",
        "/repo/backend",
        "Review binary CLI coverage",
    );

    let (list_stdout, list_stderr) = assert_success(run_fr(temp.path(), &["--list"]));
    assert!(list_stderr.is_empty());
    assert!(list_stdout.contains("Agent"));
    assert!(list_stdout.contains("Title"));
    assert!(list_stdout.contains("Directory"));
    assert!(list_stdout.contains("ID"));
    assert!(list_stdout.contains("codex"));
    assert!(list_stdout.contains("Review binary CLI coverage"));
    assert!(list_stdout.contains("/repo/backend"));
    assert!(list_stdout.contains("abc123"));
    assert!(list_stdout.contains("Showing 1 of 1 sessions"));

    let (stats_stdout, stats_stderr) = assert_success(run_fr(temp.path(), &["--stats"]));
    assert!(stats_stderr.is_empty());
    assert!(stats_stdout.contains("Index Statistics"));
    assert!(stats_stdout.contains("Total sessions          1"));
    assert!(stats_stdout.contains("Data by Agent"));
    assert!(stats_stdout.contains("codex"));

    let (rebuild_stdout, rebuild_stderr) =
        assert_success(run_fr(temp.path(), &["--rebuild", "--list"]));
    assert!(rebuild_stdout.contains("Review binary CLI coverage"));
    assert!(rebuild_stdout.contains("Showing 1 of 1 sessions"));
    assert!(rebuild_stderr.contains("Indexed 1 sessions"));
}

#[test]
fn json_uses_claude_custom_title() {
    let temp = TempDir::new().unwrap();
    let session_file = write_claude_session(
        temp.path(),
        "claude-renamed",
        "/repo/claude",
        "Original Claude prompt",
    );
    let mut transcript = fs::read_to_string(&session_file).unwrap();
    transcript.push('\n');
    transcript.push_str(
        &json!({
            "type": "custom-title",
            "customTitle": "Named Claude session",
            "sessionId": "claude-renamed"
        })
        .to_string(),
    );
    fs::write(session_file, transcript).unwrap();

    let (stdout, stderr) = assert_success(run_fr(
        temp.path(),
        &["--json", "--agent", "claude", "--all"],
    ));
    assert!(stderr.is_empty());
    let output: Value = serde_json::from_str(&stdout).unwrap();
    let sessions = output["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["id"], "claude-renamed");
    assert_eq!(sessions[0]["title"], "Named Claude session");
}

#[test]
fn json_preserves_claude_fork_name_and_selector() {
    let temp = TempDir::new().unwrap();
    let file = write_claude_session(temp.path(), "child", "/repo/claude", "Continue this work");
    let mut transcript = fs::read_to_string(&file).unwrap();
    let name = "task/subtask ⑂ check  the fallback?";
    for event in [
        json!({"type": "agent-name", "agentName": "task/subtask ⑂ old name", "sessionId": "child"}),
        json!({"type": "agent-name", "agentName": name, "sessionId": "child"}),
        json!({"type": "ai-title", "aiTitle": "Generated summary", "sessionId": "child"}),
    ] {
        transcript.push('\n');
        transcript.push_str(&event.to_string());
    }
    fs::write(file, transcript).unwrap();

    let (stdout, _) = assert_success(run_fr(
        temp.path(),
        &["--json", "--agent", "claude", "--all"],
    ));
    let output: Value = serde_json::from_str(&stdout).unwrap();
    let fork = &output["sessions"][0];
    assert_eq!(fork["name"], name);
    assert_eq!(
        fork["resume_command"],
        json!(["claude", "--resume", "child"])
    );
}

#[test]
fn json_reports_session_names_separately_from_titles() {
    let temp = TempDir::new().unwrap();
    let named = write_claude_session(
        temp.path(),
        "claude-named",
        "/repo/claude",
        "Original Claude prompt",
    );
    let mut transcript = fs::read_to_string(&named).unwrap();
    transcript.push('\n');
    transcript.push_str(
        &json!({"type": "custom-title", "customTitle": "task/subtask", "sessionId": "claude-named"})
            .to_string(),
    );
    fs::write(named, transcript).unwrap();
    write_codex_session(
        temp.path(),
        "codex-unnamed",
        "/repo/codex",
        "Unnamed Codex prompt",
    );

    let (stdout, _) = assert_success(run_fr(temp.path(), &["--json", "--all"]));
    let output: Value = serde_json::from_str(&stdout).unwrap();
    let session = |id: &str| {
        output["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|session| session["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(session("claude-named")["name"], "task/subtask");
    assert!(session("codex-unnamed")["name"].is_null());
    assert_eq!(session("codex-unnamed")["title"], "Unnamed Codex prompt");
}

#[test]
fn json_uses_claude_sidecar_custom_title() {
    let temp = TempDir::new().unwrap();
    write_claude_session(
        temp.path(),
        "claude-sidecar",
        "/repo/claude",
        "Original Claude prompt",
    );
    let sidecar_dir = temp.path().join(".claude/projects/project/claude-sidecar");
    fs::create_dir_all(&sidecar_dir).unwrap();
    fs::write(
        sidecar_dir.join("custom-title.json"),
        json!({"customTitle": "Sidecar Claude session"}).to_string(),
    )
    .unwrap();

    let (stdout, stderr) = assert_success(run_fr(
        temp.path(),
        &["--json", "--agent", "claude", "--all"],
    ));
    assert!(stderr.is_empty());
    let output: Value = serde_json::from_str(&stdout).unwrap();
    let sessions = output["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["id"], "claude-sidecar");
    assert_eq!(sessions[0]["title"], "Sidecar Claude session");
}

#[test]
fn list_removes_stale_sessions_on_incremental_refresh() {
    let temp = TempDir::new().unwrap();
    let session_file = write_codex_session(
        temp.path(),
        "gone123",
        "/repo/backend",
        "Delete stale indexed session",
    );

    let (first_stdout, _) = assert_success(run_fr(temp.path(), &["--list"]));
    assert!(first_stdout.contains("gone123"));

    fs::remove_file(session_file).unwrap();

    let (second_stdout, second_stderr) = assert_success(run_fr(temp.path(), &["--list"]));
    assert!(second_stderr.is_empty());
    assert!(second_stdout.contains("No sessions found."));
    assert!(!second_stdout.contains("gone123"));
}

#[test]
fn stats_reports_empty_index_friendly_message() {
    let temp = TempDir::new().unwrap();

    let (stdout, stderr) = assert_success(run_fr(temp.path(), &["--stats"]));

    assert!(stderr.is_empty());
    assert!(stdout.contains("No sessions indexed."));
    assert!(!stdout.contains("Index Statistics"));
}

#[test]
fn list_footer_counts_filtered_matches() {
    let temp = TempDir::new().unwrap();
    write_codex_session(
        temp.path(),
        "backend123",
        "/repo/backend",
        "Needle backend investigation",
    );
    write_codex_session(
        temp.path(),
        "frontend123",
        "/repo/frontend",
        "Frontend polish session",
    );
    write_claude_session(
        temp.path(),
        "claude123",
        "/repo/backend",
        "Claude backend architecture review",
    );
    write_pi_session(
        temp.path(),
        "pi123",
        "/repo/pi",
        "Pi adapter integration coverage",
    );
    write_kimi_session(
        temp.path(),
        "kimi123",
        "/repo/kimi",
        "Kimi adapter integration coverage",
    );

    let (query_stdout, _) = assert_success(run_fr(temp.path(), &["--list", "Needle"]));
    assert!(query_stdout.contains("backend123"));
    assert!(!query_stdout.contains("frontend123"));
    assert!(!query_stdout.contains("claude123"));
    assert!(!query_stdout.contains("pi123"));
    assert!(!query_stdout.contains("kimi123"));
    assert!(query_stdout.contains("Showing 1 of 1 sessions"));

    let (directory_stdout, _) = assert_success(run_fr(temp.path(), &["--list", "-d", "backend"]));
    assert!(directory_stdout.contains("backend123"));
    assert!(directory_stdout.contains("claude123"));
    assert!(!directory_stdout.contains("frontend123"));
    assert!(!directory_stdout.contains("pi123"));
    assert!(!directory_stdout.contains("kimi123"));
    assert!(directory_stdout.contains("Showing 2 of 2 sessions"));

    let (agent_stdout, _) = assert_success(run_fr(temp.path(), &["--list", "-a", "claude"]));
    assert!(agent_stdout.contains("claude123"));
    assert!(!agent_stdout.contains("backend123"));
    assert!(!agent_stdout.contains("frontend123"));
    assert!(!agent_stdout.contains("pi123"));
    assert!(!agent_stdout.contains("kimi123"));
    assert!(agent_stdout.contains("Showing 1 of 1 sessions"));

    let (pi_stdout, _) = assert_success(run_fr(temp.path(), &["--list", "agent:pi"]));
    assert!(pi_stdout.contains("pi123"));
    assert!(pi_stdout.contains("Pi adapter integration coverage"));
    assert!(!pi_stdout.contains("backend123"));
    assert!(!pi_stdout.contains("kimi123"));
    assert!(pi_stdout.contains("Showing 1 of 1 sessions"));

    let (kimi_stdout, _) = assert_success(run_fr(temp.path(), &["--list", "agent:kimi"]));
    assert!(kimi_stdout.contains("kimi123"));
    assert!(kimi_stdout.contains("Kimi adapter integration coverage"));
    assert!(!kimi_stdout.contains("pi123"));
    assert!(kimi_stdout.contains("Showing 1 of 1 sessions"));
}

#[test]
fn lists_antigravity_cursor_and_grok_sessions() {
    let temp = TempDir::new().unwrap();
    write_new_agent_sessions(temp.path());

    let (stdout, stderr) = assert_success(run_fr(temp.path(), &["--list"]));

    assert!(stderr.is_empty());
    for expected in [
        "antigravity",
        "Antigravity binary coverage",
        "cursor",
        "Cursor binary coverage",
        "grok",
        "Grok binary coverage",
    ] {
        assert!(
            stdout.contains(expected),
            "missing {expected} in:\n{stdout}"
        );
    }
    assert!(stdout.contains("Showing 3 of 3 sessions"));
}

#[test]
fn json_output_is_stable_and_paginated() {
    let temp = TempDir::new().unwrap();
    for (id, prompt) in [
        ("json-a", "JSON pagination alpha"),
        ("json-b", "JSON pagination beta"),
        ("json-c", "JSON pagination gamma"),
    ] {
        write_codex_session(temp.path(), id, "/repo/json", prompt);
        thread::sleep(Duration::from_millis(10));
    }

    let (first_stdout, first_stderr) = assert_success(run_fr(
        temp.path(),
        &["--json", "--limit", "2", "JSON pagination"],
    ));
    assert!(first_stderr.is_empty());
    let first: Value = serde_json::from_str(&first_stdout).unwrap();
    assert_eq!(first["schema_version"], 1);
    assert_eq!(first["meta"]["state"], "more");
    assert_eq!(first["meta"]["total"], 3);
    assert_eq!(first["meta"]["offset"], 0);
    assert_eq!(first["meta"]["limit"], 2);
    assert_eq!(first["meta"]["returned"], 2);
    assert_eq!(first["meta"]["next_offset"], 2);
    let first_sessions = first["sessions"].as_array().unwrap();
    assert_eq!(first_sessions.len(), 2);
    for session in first_sessions {
        assert_eq!(session["agent"], "codex");
        assert_eq!(session["directory"], "/repo/json");
        assert_eq!(session["message_count"], 1);
        assert!(session["timestamp"].as_str().is_some());
        assert_eq!(session["resume_command"][0], "codex");
        assert_eq!(session["resume_command"][1], "resume");
        assert!(session.get("content").is_none());
        assert!(session.get("mtime").is_none());
        assert!(session.get("yolo").is_none());
    }

    let (second_stdout, second_stderr) = assert_success(run_fr(
        temp.path(),
        &["--json", "--limit", "2", "--offset", "2", "JSON pagination"],
    ));
    assert!(second_stderr.is_empty());
    let second: Value = serde_json::from_str(&second_stdout).unwrap();
    assert_eq!(second["meta"]["state"], "complete");
    assert_eq!(second["meta"]["returned"], 1);
    assert!(second["meta"]["next_offset"].is_null());

    let mut ids: Vec<_> = first_sessions
        .iter()
        .chain(second["sessions"].as_array().unwrap())
        .map(|session| session["id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids, vec!["json-a", "json-b", "json-c"]);

    let (past_stdout, _) = assert_success(run_fr(
        temp.path(),
        &["--json", "--offset", "99", "JSON pagination"],
    ));
    let past: Value = serde_json::from_str(&past_stdout).unwrap();
    assert_eq!(past["meta"]["state"], "past_end");
    assert_eq!(past["meta"]["returned"], 0);

    let (all_stdout, _) = assert_success(run_fr(
        temp.path(),
        &["--json", "--all", "--offset", "1", "JSON pagination"],
    ));
    let all: Value = serde_json::from_str(&all_stdout).unwrap();
    assert_eq!(all["meta"]["state"], "complete");
    assert_eq!(all["meta"]["returned"], 2);
}

#[test]
fn xdg_cache_home_controls_index_location() {
    let temp = TempDir::new().unwrap();
    let xdg_cache_home = temp.path().join("custom-cache");
    write_codex_session(temp.path(), "xdg123", "/repo/backend", "XDG cache");

    let output = Command::new(env!("CARGO_BIN_EXE_fr"))
        .arg("--list")
        .env_clear()
        .env("HOME", temp.path())
        .env("XDG_CACHE_HOME", &xdg_cache_home)
        .output()
        .unwrap();
    assert_success(output);

    assert!(
        xdg_cache_home
            .join("fast-resume/tantivy_index/meta.json")
            .is_file()
    );
    assert!(!temp.path().join(".cache/fast-resume").exists());
}

#[test]
fn relative_xdg_cache_home_is_ignored() {
    let temp = TempDir::new().unwrap();
    write_codex_session(
        temp.path(),
        "xdg-relative",
        "/repo/backend",
        "Invalid XDG cache",
    );

    let output = Command::new(env!("CARGO_BIN_EXE_fr"))
        .arg("--list")
        .env_clear()
        .env("HOME", temp.path())
        .env("XDG_CACHE_HOME", "relative-cache")
        .output()
        .unwrap();
    assert_success(output);

    assert!(
        temp.path()
            .join(".cache/fast-resume/tantivy_index/meta.json")
            .is_file()
    );
}

#[test]
fn claude_config_dir_replaces_the_default_claude_home() {
    let temp = TempDir::new().unwrap();
    let claude_home = temp.path().join("xdg/claude");
    write_claude_session(
        temp.path(),
        "claude-default",
        "/repo/default",
        "Default Claude home",
    );
    write_claude_session_in(
        &claude_home,
        "claude-relocated",
        "/repo/relocated",
        "Relocated Claude home",
    );

    let (stdout, _) = assert_success(run_fr_with_env(
        temp.path(),
        &["--json", "--all"],
        &[("CLAUDE_CONFIG_DIR", claude_home.as_os_str())],
    ));

    assert_eq!(json_session_ids(&stdout), ["claude-relocated"]);
}

#[test]
fn empty_claude_config_dir_uses_the_default_claude_home() {
    let temp = TempDir::new().unwrap();
    write_claude_session(
        temp.path(),
        "claude-default",
        "/repo/default",
        "Default Claude home",
    );

    let (stdout, _) = assert_success(run_fr_with_env(
        temp.path(),
        &["--json", "--all"],
        &[("CLAUDE_CONFIG_DIR", OsStr::new(""))],
    ));

    assert_eq!(json_session_ids(&stdout), ["claude-default"]);
}

#[test]
fn codex_home_relocates_sessions_and_thread_names() {
    let temp = TempDir::new().unwrap();
    let codex_home = temp.path().join("xdg/codex");
    write_codex_session_in(
        &codex_home,
        "codex-relocated",
        "/repo/relocated",
        "Relocated Codex prompt",
    );
    write_jsonl(
        &codex_home.join("session_index.jsonl"),
        &[json!({"id": "codex-relocated", "thread_name": "Relocated Codex thread"})],
    );

    let (stdout, _) = assert_success(run_fr_with_env(
        temp.path(),
        &["--json", "--all"],
        &[("CODEX_HOME", codex_home.as_os_str())],
    ));

    let output: Value = serde_json::from_str(&stdout).unwrap();
    let sessions = output["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["id"], "codex-relocated");
    assert_eq!(sessions[0]["title"], "Relocated Codex thread");
}

#[test]
fn broken_index_fails_loudly_instead_of_reporting_zero_sessions() {
    let temp = TempDir::new().unwrap();
    write_codex_session(temp.path(), "broken123", "/repo/backend", "Broken index");
    assert_success(run_fr(temp.path(), &["--list"]));

    let meta = temp
        .path()
        .join(".cache/fast-resume/tantivy_index/meta.json");
    fs::write(meta, "not json").unwrap();

    let (stdout, stderr) = assert_failure(run_fr(temp.path(), &["--json"]));
    assert!(stdout.is_empty());
    assert!(!stderr.is_empty());
}

#[test]
fn flag_polish_covers_alias_conflicts_and_stats_filters() {
    let temp = TempDir::new().unwrap();
    write_codex_session(
        temp.path(),
        "codex123",
        "/repo/backend",
        "Codex stats session",
    );
    write_claude_session(
        temp.path(),
        "claude123",
        "/repo/frontend",
        "Claude stats session prompt",
    );

    let (alias_stdout, _) = assert_success(run_fr(temp.path(), &["--no-tui"]));
    assert!(alias_stdout.contains("codex123"));

    let (stats_stdout, _) = assert_success(run_fr(temp.path(), &["--stats", "-a", "codex"]));
    assert!(stats_stdout.contains("Total sessions          1"));
    assert!(stats_stdout.contains("codex"));
    assert!(!stats_stdout.contains("claude"));

    let (dir_stats_stdout, _) = assert_success(run_fr(temp.path(), &["--stats", "-d", "frontend"]));
    assert!(dir_stats_stdout.contains("Total sessions          1"));

    let (context_stdout, _) =
        assert_success(run_fr(temp.path(), &["--agent-context", "--limit", "5"]));
    assert!(context_stdout.starts_with("---\nname: fast-resume\n"));

    let (stdout, stderr) = assert_failure(run_fr(temp.path(), &["--images", "--no-images"]));
    assert!(stdout.is_empty());
    assert!(stderr.contains("cannot be used with"));
}

#[test]
fn incremental_refresh_after_rebuild_reparses_nothing() {
    let temp = TempDir::new().unwrap();
    write_codex_session(
        temp.path(),
        "parity-codex",
        "/repo/backend",
        "Codex parity session",
    );
    write_claude_session(
        temp.path(),
        "parity-claude",
        "/repo/backend",
        "Claude parity session prompt",
    );
    assert_success(run_fr(temp.path(), &["--rebuild", "--list"]));

    let output = Command::new(env!("CARGO_BIN_EXE_fr"))
        .arg("--list")
        .env_clear()
        .env("HOME", temp.path())
        .env("FAST_RESUME_TRACE_REFRESH", "1")
        .output()
        .unwrap();
    let (_, stderr) = assert_success(output);

    for agent in ["codex", "claude"] {
        let line = stderr
            .lines()
            .find(|line| line.starts_with(&format!("refresh {agent}:")))
            .unwrap_or_else(|| panic!("missing trace for {agent}:\n{stderr}"));
        assert!(
            line.contains("changed=0") && line.contains("deleted=0"),
            "rebuild mtimes were not accepted by the incremental scan: {line}"
        );
    }
}

#[test]
fn no_refresh_serves_the_existing_index_without_scanning() {
    let temp = TempDir::new().unwrap();
    write_codex_session(temp.path(), "seen123", "/repo/backend", "Seen session");

    let (before_stdout, _) = assert_success(run_fr(temp.path(), &["--list", "--no-refresh"]));
    assert!(before_stdout.contains("No sessions found."));

    assert_success(run_fr(temp.path(), &["--list"]));
    write_codex_session(temp.path(), "unseen123", "/repo/backend", "Unseen session");

    let (stdout, stderr) = assert_success(run_fr(temp.path(), &["--json", "--no-refresh"]));
    assert!(stderr.is_empty());
    assert!(stdout.contains("seen123"));
    assert!(!stdout.contains("unseen123"));

    let (stdout, stderr) = assert_failure(run_fr(temp.path(), &["--no-refresh"]));
    assert!(stdout.is_empty());
    assert!(stderr.contains("--no-refresh"));
}

#[test]
fn agent_context_exposes_the_portable_skill() {
    let temp = TempDir::new().unwrap();

    let (stdout, stderr) = assert_success(run_fr(temp.path(), &["--agent-context"]));

    assert!(stderr.is_empty());
    assert!(stdout.starts_with("---\nname: fast-resume\n"));
    assert!(stdout.contains("fr --json --limit 10"));
    assert!(stdout.contains("meta.next_offset"));
}

#[test]
fn json_empty_results_and_invalid_pagination_are_explicit() {
    let temp = TempDir::new().unwrap();

    let (empty_stdout, empty_stderr) =
        assert_success(run_fr(temp.path(), &["--json", "no-such-session"]));
    assert!(empty_stderr.is_empty());
    let empty: Value = serde_json::from_str(&empty_stdout).unwrap();
    assert_eq!(empty["sessions"], json!([]));
    assert_eq!(empty["meta"]["state"], "complete");
    assert_eq!(empty["meta"]["total"], 0);
    assert_eq!(empty["meta"]["returned"], 0);

    for args in [
        vec!["--json", "--limit", "0"],
        vec!["--json", "--limit", "invalid"],
        vec!["--json", "--all", "--limit", "2"],
        vec!["--limit", "2"],
    ] {
        let (stdout, stderr) = assert_failure(run_fr(temp.path(), &args));
        assert!(stdout.is_empty());
        assert!(!stderr.is_empty());
    }
}

#[test]
fn json_listing_carries_the_style_of_each_listed_agent() {
    let temp = TempDir::new().unwrap();
    write_codex_session(temp.path(), "styled123", "/work/styled", "Styled prompt");

    let (stdout, _) = assert_success(run_fr(temp.path(), &["--json", "--all"]));
    let output: Value = serde_json::from_str(&stdout).unwrap();

    let sessions = output["sessions"].as_array().unwrap();
    assert!(!sessions.is_empty());
    for session in sessions {
        let style = &output["agents"][session["agent"].as_str().unwrap()];
        assert!(
            style["badge"].is_string(),
            "agents[{}] has no badge",
            session["agent"]
        );
        assert_eq!(
            style["color"].as_array().map(Vec::len),
            Some(3),
            "agents[{}].color is not [r, g, b]",
            session["agent"]
        );
    }
}

/// A `codex exec` run as rollouts record it: approval "never" inside a
/// workspace-write sandbox, which fr records as yolo.
fn write_codex_exec_session(home: &Path, id: &str) {
    let session_dir = home.join(".codex/sessions/2026/06/28");
    fs::create_dir_all(&session_dir).unwrap();
    write_jsonl(
        &session_dir.join(format!("rollout-2026-06-28T12-00-00-{id}.jsonl")),
        &[
            json!({"type": "session_meta", "payload": {"id": id, "cwd": "/repo/exec"}}),
            json!({"type": "turn_context", "payload": {"approval_policy": "never", "sandbox_policy": {"type": "workspace-write"}}}),
            json!({"type": "event_msg", "payload": {"type": "user_message", "message": "Exec prompt"}}),
            json!({"type": "response_item", "payload": {"role": "assistant", "content": [{"text": "Done"}]}}),
        ],
    );
}

#[test]
fn no_yolo_drops_the_bypass_flag_a_recorded_yolo_session_gets() {
    let temp = TempDir::new().unwrap();
    write_codex_exec_session(temp.path(), "exec123");
    let bypass = "--dangerously-bypass-approvals-and-sandbox";
    let resume_command = |args: &[&str]| -> Vec<String> {
        let (stdout, _) = assert_success(run_fr(temp.path(), args));
        let output: Value = serde_json::from_str(&stdout).unwrap();
        serde_json::from_value(output["sessions"][0]["resume_command"].clone()).unwrap()
    };

    assert!(
        resume_command(&["--json", "--all"])
            .iter()
            .any(|arg| arg == bypass)
    );
    assert!(
        !resume_command(&["--json", "--all", "--no-yolo"])
            .iter()
            .any(|arg| arg == bypass)
    );
}

#[test]
fn yolo_and_no_yolo_cannot_be_combined() {
    let temp = TempDir::new().unwrap();

    let (stdout, stderr) = assert_failure(run_fr(temp.path(), &["--json", "--yolo", "--no-yolo"]));

    assert!(stdout.is_empty());
    assert!(stderr.contains("cannot be used with"), "{stderr}");
}

/// The SQLite store of an OpenCode install, where the adapter looks for it under `home`.
fn open_opencode_store(home: &Path) -> rusqlite::Connection {
    let data_dir = home.join(".local/share/opencode");
    fs::create_dir_all(&data_dir).unwrap();
    rusqlite::Connection::open(data_dir.join("opencode.db")).unwrap()
}

/// A session as OpenCode 1.x stores it, across `session`, `message` and `part`.
fn write_opencode_1_session(store: &rusqlite::Connection, id: &str, directory: &str, prompt: &str) {
    store
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS session (
                id TEXT PRIMARY KEY, title TEXT, directory TEXT,
                time_created INTEGER, time_updated INTEGER
            );
            CREATE TABLE IF NOT EXISTS message (
                id TEXT PRIMARY KEY, session_id TEXT, time_created INTEGER, data TEXT
            );
            CREATE TABLE IF NOT EXISTS part (
                id TEXT PRIMARY KEY, message_id TEXT, session_id TEXT,
                time_created INTEGER, data TEXT
            );",
        )
        .unwrap();
    store
        .execute(
            "INSERT INTO session VALUES (?1, 'OpenCode 1 thread', ?2, 1720000000000, 1720000000000)",
            (id, directory),
        )
        .unwrap();
    store
        .execute(
            "INSERT INTO message VALUES (?1, ?2, 1720000000001, ?3)",
            (format!("msg-{id}"), id, json!({"role": "user"}).to_string()),
        )
        .unwrap();
    store
        .execute(
            "INSERT INTO part VALUES (?1, ?2, ?3, 1720000000002, ?4)",
            (
                format!("part-{id}"),
                format!("msg-{id}"),
                id,
                json!({"type": "text", "text": prompt}).to_string(),
            ),
        )
        .unwrap();
}

/// A session as OpenCode 2.4 stores it: a row in `session_v2`, its messages in `session_message`,
/// and the assistant's reply as a text part in `session_part`, where the message keeps no content.
fn write_opencode_2_session(
    store: &rusqlite::Connection,
    id: &str,
    directory: &str,
    prompt: &str,
    reply: &str,
) {
    store
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS session_v2 (
                id TEXT PRIMARY KEY, title TEXT, directory TEXT,
                time_created INTEGER, time_updated INTEGER
            );
            CREATE TABLE IF NOT EXISTS session_message (
                id TEXT PRIMARY KEY, session_id TEXT NOT NULL, type TEXT NOT NULL,
                seq INTEGER NOT NULL, time_created INTEGER NOT NULL,
                time_updated INTEGER NOT NULL, data TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS session_part (
                message_id TEXT NOT NULL, session_id TEXT NOT NULL, ordinal INTEGER NOT NULL,
                type TEXT NOT NULL, call_id TEXT, time_created INTEGER NOT NULL,
                time_updated INTEGER NOT NULL, data TEXT NOT NULL,
                PRIMARY KEY (message_id, ordinal)
            );",
        )
        .unwrap();
    store
        .execute(
            "INSERT INTO session_v2 VALUES (?1, 'OpenCode 2 thread', ?2, 1720000000000, 1720000000000)",
            (id, directory),
        )
        .unwrap();
    store
        .execute(
            "INSERT INTO session_message VALUES (?1, ?2, 'user', 0, 1720000000001, 1720000000001, ?3)",
            (
                format!("msg-{id}-user"),
                id,
                json!({"text": prompt}).to_string(),
            ),
        )
        .unwrap();
    store
        .execute(
            "INSERT INTO session_message VALUES (?1, ?2, 'assistant', 1, 1720000000002, 1720000000002, ?3)",
            (
                format!("msg-{id}-assistant"),
                id,
                json!({"agent": "build", "content": []}).to_string(),
            ),
        )
        .unwrap();
    store
        .execute(
            "INSERT INTO session_part
                (message_id, session_id, ordinal, type, time_created, time_updated, data)
             VALUES (?1, ?2, 0, 'text', 1720000000003, 1720000000003, ?3)",
            (
                format!("msg-{id}-assistant"),
                id,
                json!({"type": "text", "text": reply}).to_string(),
            ),
        )
        .unwrap();
}

#[test]
fn lists_a_session_from_an_opencode_2_store() {
    let temp = TempDir::new().unwrap();
    let store = open_opencode_store(temp.path());
    write_opencode_2_session(
        &store,
        "ses_two",
        "/work/two",
        "quartzfinch prompt",
        "tansyreply answer",
    );
    drop(store);

    let (stdout, _) = assert_success(run_fr(temp.path(), &["--json", "--all"]));

    let output: Value = serde_json::from_str(&stdout).unwrap();
    let sessions = output["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["agent"], "opencode");
    assert_eq!(sessions[0]["id"], "ses_two");
    assert_eq!(sessions[0]["title"], "OpenCode 2 thread");
    assert_eq!(sessions[0]["directory"], "/work/two");
    assert_eq!(sessions[0]["message_count"], 2);
    assert_eq!(
        sessions[0]["resume_command"],
        json!(["opencode", "/work/two", "--session", "ses_two"])
    );
    // The prompt comes from session_message and the reply from session_part, so a search for the
    // words of either finds the session.
    for word in ["quartzfinch", "tansyreply"] {
        let (found, _) = assert_success(run_fr(temp.path(), &["--json", "--all", word]));
        assert_eq!(json_session_ids(&found), vec!["ses_two"], "{word}");
    }
}

#[test]
fn lists_each_session_of_a_store_migrated_from_opencode_1_once() {
    let temp = TempDir::new().unwrap();
    // OpenCode 2 copies the 1.x sessions into its own tables and leaves the 1.x tables beside
    // them. The two copies carry different titles here, so the listing shows which one it read.
    let store = open_opencode_store(temp.path());
    write_opencode_1_session(&store, "ses_old", "/work/old", "marmotlantern prompt");
    write_opencode_2_session(
        &store,
        "ses_old",
        "/work/old",
        "marmotlantern prompt",
        "marmotreply answer",
    );
    drop(store);

    let (stdout, _) = assert_success(run_fr(temp.path(), &["--json", "--all"]));

    assert_eq!(json_session_ids(&stdout), vec!["ses_old"]);
    let output: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(output["sessions"][0]["title"], "OpenCode 2 thread");
    // The reply exists only in the 2.x copy, so finding it shows that copy is the one read.
    let (found, _) = assert_success(run_fr(temp.path(), &["--json", "--all", "marmotreply"]));
    assert_eq!(json_session_ids(&found), vec!["ses_old"]);

    // A session that OpenCode 2 makes next joins the listing on the following refresh.
    let store = open_opencode_store(temp.path());
    write_opencode_2_session(
        &store,
        "ses_new",
        "/work/new",
        "heronbasalt prompt",
        "heronreply answer",
    );
    drop(store);

    let (stdout, _) = assert_success(run_fr(temp.path(), &["--json", "--all"]));

    let mut ids = json_session_ids(&stdout);
    ids.sort_unstable();
    assert_eq!(ids, vec!["ses_new", "ses_old"]);
    for (word, id) in [("heronbasalt", "ses_new"), ("heronreply", "ses_new")] {
        let (found, _) = assert_success(run_fr(temp.path(), &["--json", "--all", word]));
        assert_eq!(json_session_ids(&found), vec![id], "{word}");
    }
}

#[test]
fn lists_a_session_from_an_opencode_1_store() {
    let temp = TempDir::new().unwrap();
    let store = open_opencode_store(temp.path());
    write_opencode_1_session(&store, "ses_one", "/work/one", "otterpebble prompt");
    drop(store);

    let (stdout, _) = assert_success(run_fr(temp.path(), &["--json", "--all"]));

    let output: Value = serde_json::from_str(&stdout).unwrap();
    let sessions = output["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0]["agent"], "opencode");
    assert_eq!(sessions[0]["id"], "ses_one");
    assert_eq!(sessions[0]["title"], "OpenCode 1 thread");
    assert_eq!(sessions[0]["directory"], "/work/one");
    assert_eq!(sessions[0]["message_count"], 1);
    assert_eq!(
        sessions[0]["resume_command"],
        json!(["opencode", "/work/one", "--session", "ses_one"])
    );
    let (found, _) = assert_success(run_fr(temp.path(), &["--json", "--all", "otterpebble"]));
    assert_eq!(json_session_ids(&found), vec!["ses_one"]);
}
