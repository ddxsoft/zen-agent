//! Image-only entry point. Reuse the existing filesystem contracts inside Docker.
use anyhow::{ensure, Result};
use std::{
    io::{Read, Write},
    path::Path,
};
use zen_agent_domain::{SandboxCapability, SandboxExecResult, ToolBackend};
use zen_agent_ports::{ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort};

fn configure_session_environment(command: &mut tokio::process::Command) {
    command
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("HOME", "/tmp")
        .env("LANG", "C.UTF-8")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
}

fn session_process_command(argv: &[String], limit: usize) -> Result<tokio::process::Command> {
    ensure!(
        !argv.is_empty() && (1..=1024 * 1024).contains(&limit),
        "session.invalid_command"
    );
    let mut command = tokio::process::Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .current_dir("/workspace")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    configure_session_environment(&mut command);
    #[cfg(unix)]
    command.process_group(0);
    Ok(command)
}

#[cfg(unix)]
async fn quiesce_process_group(pgid: u32) -> Result<()> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    zen_agent_sandbox_protocol::init_runtime::quiesce_workload_tree(pgid, deadline)
        .await
        .map_err(|err| anyhow::anyhow!("session_worker quiesce failed: {err:?}"))
}

async fn process(
    argv: Vec<String>,
    stdin: Vec<u8>,
    limit: usize,
    timeout_ms: u64,
) -> Result<SandboxExecResult> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    #[cfg(target_os = "linux")]
    unsafe {
        libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0);
    }
    let mut command = session_process_command(&argv, limit)?;
    let mut child = command
        .spawn()
        .map_err(|_| anyhow::anyhow!("session.dependency_unavailable"))?;
    let pid = child
        .id()
        .ok_or_else(|| anyhow::anyhow!("session.process_failed"))?;
    let mut input = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let operation = async {
        let mut out = Vec::new();
        let mut err = Vec::new();
        tokio::try_join!(
            async {
                if let Err(error) = input.write_all(&stdin).await {
                    if error.kind() != std::io::ErrorKind::BrokenPipe {
                        return Err(error);
                    }
                }
                if let Err(error) = input.shutdown().await {
                    if error.kind() != std::io::ErrorKind::BrokenPipe {
                        return Err(error);
                    }
                }
                Ok::<_, std::io::Error>(())
            },
            async {
                stdout.take(limit as u64 + 1).read_to_end(&mut out).await?;
                Ok::<_, std::io::Error>(())
            },
            async {
                stderr.take(limit as u64 + 1).read_to_end(&mut err).await?;
                Ok::<_, std::io::Error>(())
            }
        )?;
        let mut truncated = out.len() > limit || err.len() > limit;
        if out.len() > limit {
            out.truncate(limit);
        }
        let remaining_for_err = limit.saturating_sub(out.len());
        if err.len() > remaining_for_err {
            err.truncate(remaining_for_err);
            truncated = true;
        }
        let status = child.wait().await?;
        Ok::<_, anyhow::Error>((status.code().unwrap_or(255), out, err, truncated))
    };
    let result = tokio::time::timeout(
        std::time::Duration::from_millis(timeout_ms.clamp(1, 55000)),
        operation,
    )
    .await;
    match result {
        Ok(Ok((code, out, err, truncated))) => {
            #[cfg(unix)]
            if quiesce_process_group(pid).await.is_err() {
                // Escaped descendants (e.g. via setsid()) remain alive; fail closed so outer
                // execution stops and removes the container.
                std::process::exit(75);
            }
            Ok(SandboxExecResult::new(
                code,
                out,
                err,
                truncated,
                limit as u64,
            )?)
        }
        _ => {
            #[cfg(unix)]
            let _ = quiesce_process_group(pid).await;
            let _ = child.kill().await;
            let _ = child.wait().await;
            // Outer execution stops the whole container, including any escaped descendants.
            std::process::exit(75);
        }
    }
}

fn plain_relative(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && !path.contains(['\\', ':'])
            && path
                .split('/')
                .all(|p| !p.is_empty() && p != "." && p != ".."),
        "session.invalid_program_path"
    );
    Ok(())
}

async fn local(request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
    use zen_agent_domain::{
        ExecutableSourceKind, LocalExecutableToolManifestSnapshot, ManagedRuntimeKind,
    };
    ensure!(
        request
            .context
            .sandbox_profile
            .allows(SandboxCapability::LocalProcess),
        "sandbox missing LocalProcess"
    );
    ensure!(
        !request.tool_name.is_empty()
            && request.tool_name != "."
            && request.tool_name != ".."
            && !request.tool_name.contains("..")
            && request
                .tool_name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')),
        "session.invalid_program_path"
    );
    let root = Path::new("/opt/zen-agent/extensions").join(&request.tool_name);
    let raw = std::fs::read(root.join("manifest.json"))
        .map_err(|_| anyhow::anyhow!("session.dependency_unavailable"))?;
    ensure!(raw.len() <= 65536, "session.invalid_program_manifest");
    let manifest: LocalExecutableToolManifestSnapshot = serde_json::from_slice(&raw)?;
    ensure!(
        manifest.normalized_tool_name == request.tool_name
            && manifest.required_env_names.is_empty()
            && manifest.required_config_keys.is_empty(),
        "session.dependency_unavailable"
    );
    ensure!(
        matches!(
            (&request.backend, manifest.source_kind),
            (
                Some(ToolBackend::LocalPluginExecutable),
                ExecutableSourceKind::PluginLocal
            ) | (
                Some(ToolBackend::LocalSkillExecutable),
                ExecutableSourceKind::SkillPackageLocal
            )
        ),
        "session.invalid_program_manifest"
    );
    let entry = manifest
        .entrypoint
        .script_entrypoint
        .as_deref()
        .unwrap_or(&manifest.entrypoint.command);
    plain_relative(entry)?;
    let path = root.join(entry);
    let path = path
        .canonicalize()
        .map_err(|_| anyhow::anyhow!("session.dependency_unavailable"))?;
    ensure!(path.starts_with(&root), "session.invalid_program_path");
    let mut argv = match manifest.entrypoint.runtime_kind {
        Some(ManagedRuntimeKind::Python) => vec![
            "/usr/local/bin/python3".into(),
            "-I".into(),
            path.to_string_lossy().into_owned(),
        ],
        Some(ManagedRuntimeKind::Node) => vec![
            "/usr/local/bin/node".into(),
            path.to_string_lossy().into_owned(),
        ],
        None => vec![path.to_string_lossy().into_owned()],
    };
    argv.extend(manifest.entrypoint.args.clone());
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Input {
        input_json: String,
    }
    let input: Input = serde_json::from_str(&request.input_json)?;
    let _: serde_json::Value = serde_json::from_str(&input.input_json)?;
    let mut input = input.input_json.into_bytes();
    input.push(b'\n');
    let output = process(
        argv,
        input,
        manifest.max_result_bytes.unwrap_or(8192).min(1024 * 1024),
        manifest.timeout_ms,
    )
    .await?;
    Ok(
        if request.backend == Some(ToolBackend::LocalPluginExecutable) {
            zen_agent_adapters::LocalPluginExecutableToolExecutor::map_session_output(
                &manifest, &output,
            )
        } else {
            zen_agent_adapters::LocalSkillExecutableToolExecutor::map_session_output(
                &manifest, &output,
            )
        },
    )
}

async fn run() -> Result<ToolExecutionResult> {
    ensure!(
        cfg!(target_os = "linux") && Path::new("/.dockerenv").is_file(),
        "session.worker_container_required"
    );
    let mut raw = Vec::new();
    std::io::stdin()
        .take(1024 * 1024 + 1)
        .read_to_end(&mut raw)?;
    ensure!(raw.len() <= 1024 * 1024, "session.input_limit");
    let request: ToolExecutionRequest = serde_json::from_slice(&raw)?;
    ensure!(
        request.context.authorization_root == Path::new("/workspace")
            && (request.context.working_directory == Path::new("/workspace")
                || request.tool_name.starts_with("native.git.")
                    && request.context.working_directory == Path::new("/workspace/repo")),
        "session.invalid_cwd"
    );
    if matches!(
        request.backend,
        Some(ToolBackend::LocalSkillExecutable | ToolBackend::LocalPluginExecutable)
    ) {
        return local(request).await;
    }
    if request.tool_name == "native.shell.run" {
        ensure!(
            request
                .context
                .sandbox_profile
                .allows(SandboxCapability::Shell),
            "sandbox missing Shell"
        );
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Shell {
            command: String,
            #[serde(default)]
            repeat_reason: Option<String>,
            #[serde(default)]
            workspace_files: Option<String>,
            #[serde(default)]
            cwd_relative: Option<String>,
        }
        let input: Shell = serde_json::from_str(&request.input_json)?;
        ensure!(
            !input.command.trim().is_empty() && input.command.len() <= 4096,
            "session.invalid_command"
        );
        ensure!(
            zen_agent_domain::normalize_cwd_relative(input.cwd_relative.as_deref())
                .map(|cwd| cwd == ".")
                .unwrap_or(false),
            "session.invalid_cwd"
        );
        let _ = (input.repeat_reason, input.workspace_files);
        let result = process(
            vec!["/bin/sh".into(), "-c".into(), input.command],
            Vec::new(),
            65536,
            55000,
        )
        .await?;
        let output=serde_json::json!({"exit_status":result.exit_code(),"stdout":String::from_utf8_lossy(result.stdout()),"stderr":String::from_utf8_lossy(result.stderr()),"truncated":false,"returned_bytes":result.stdout().len()+result.stderr().len()}).to_string();
        return Ok(if result.exit_code() == 0 {
            ToolExecutionResult::succeeded(output)
        } else {
            ToolExecutionResult::failed_with_evidence("session.process_failed", output)
        });
    }
    if request.tool_name.starts_with("native.git.") {
        return git_query(request).await;
    }
    ensure!(
        request.tool_name.starts_with("native.fs.") || request.tool_name == "native.echo",
        "session.worker_tool_not_allowed"
    );
    zen_agent_adapters::NativeToolExecutor::for_p4_m3()
        .execute_tool(request)
        .await
}

async fn git_query(request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
    use zen_agent_domain::{ReadonlyGitDiffScope, ReadonlyGitQueryKind};
    ensure!(
        request.context.working_directory == Path::new("/workspace/repo"),
        "repository.not_bound"
    );
    ensure!(
        request
            .context
            .sandbox_profile
            .allows(SandboxCapability::FilesystemRead),
        "sandbox missing FilesystemRead"
    );
    let root = Path::new("/workspace/repo");
    ensure!(
        std::fs::canonicalize(root)? == root
            && std::fs::symlink_metadata(root.join(".git"))?.is_dir()
            && !std::fs::symlink_metadata(root.join(".git"))?
                .file_type()
                .is_symlink(),
        "repository.invalid_local_clone"
    );
    let query =
        zen_agent_adapters::parse_native_git_input(&request.tool_name, &request.input_json)?;
    let mut argv = vec![
        "/usr/bin/git".into(),
        "--no-pager".into(),
        "--no-optional-locks".into(),
        "--literal-pathspecs".into(),
        "-c".into(),
        "core.hooksPath=/dev/null".into(),
        "-c".into(),
        "core.fsmonitor=false".into(),
        "-c".into(),
        "log.showSignature=false".into(),
        "-c".into(),
        "diff.external=".into(),
        "-c".into(),
        "submodule.recurse=false".into(),
        "-c".into(),
        "diff.ignoreSubmodules=all".into(),
        "-c".into(),
        "protocol.allow=never".into(),
        "-C".into(),
        "/workspace/repo".into(),
    ];
    match query.query_kind {
        ReadonlyGitQueryKind::Status => {
            argv.extend(["status".into(), "--porcelain=v1".into()]);
            if query.include_branch {
                argv.push("--branch".into());
            }
        }
        ReadonlyGitQueryKind::Log => argv.extend([
            "log".into(),
            "--no-decorate".into(),
            "--format=%H %s".into(),
            format!("--max-count={}", query.max_count),
            query.ref_name.clone().unwrap(),
            "--".into(),
        ]),
        ReadonlyGitQueryKind::Diff => {
            argv.extend([
                "diff".into(),
                "--no-ext-diff".into(),
                "--no-textconv".into(),
            ]);
            if query.scope == ReadonlyGitDiffScope::Staged {
                argv.push("--cached".into());
            }
            argv.push("--".into());
            argv.extend(query.pathspecs.clone());
        }
        ReadonlyGitQueryKind::Show => {
            argv.extend([
                "show".into(),
                "--no-ext-diff".into(),
                "--no-textconv".into(),
                query.ref_name.clone().unwrap(),
                "--".into(),
            ]);
            argv.extend(query.pathspecs.clone());
        }
    }
    let output = process(argv, vec![], query.max_output_bytes as usize, 55000).await?;
    let evidence=serde_json::json!({"contract_kind":"readonly_git_output","tool_name":request.tool_name,"query_kind":query.query_kind.as_str(),"state":if output.exit_code()==0 {"succeeded"} else {"failed"},"repo_root":"/workspace/repo","ref_name":query.ref_name,"pathspecs":query.pathspecs,"stdout":String::from_utf8_lossy(output.stdout()),"truncated":false,"original_bytes":output.stdout().len(),"output_bytes":output.stdout().len()}).to_string();
    Ok(if output.exit_code() == 0 {
        ToolExecutionResult::succeeded(evidence)
    } else {
        ToolExecutionResult::failed_with_evidence("repository.local_query_failed", evidence)
    })
}
fn prepare_repository_bundle_export(repo: &Path, export: &Path, sha: &str) -> Result<()> {
    ensure!(
        zen_agent_domain::valid_repository_sha(sha),
        "repository.invalid_commit"
    );
    std::fs::create_dir_all(export.join("objects/info"))?;
    std::fs::create_dir_all(export.join("refs/heads"))?;
    std::fs::write(export.join("HEAD"), b"ref: refs/heads/candidate\n")?;
    std::fs::write(export.join("refs/heads/candidate"), format!("{sha}\n"))?;
    std::fs::write(
        export.join("objects/info/alternates"),
        format!("{}\n", repo.join(".git/objects").display()),
    )?;
    std::fs::write(
        export.join("config"),
        if sha.len() == 64 {
            "[core]\nrepositoryformatversion = 1\nbare = true\n[extensions]\nobjectformat = sha256\n"
        } else {
            "[core]\nrepositoryformatversion = 0\nbare = true\n"
        },
    )?;
    Ok(())
}

fn configure_repository_bundle_environment(command: &mut tokio::process::Command) {
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", "/tmp")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1");
}
fn repository_bundle_command(export: &Path, temporary: &Path) -> tokio::process::Command {
    let mut command = tokio::process::Command::new("/usr/bin/git");
    command
        .args([
            "--no-pager",
            "--no-replace-objects",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "protocol.allow=never",
            "bundle",
            "create",
        ])
        .arg(temporary)
        .arg("refs/heads/candidate")
        .arg("--")
        .current_dir(export)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    configure_repository_bundle_environment(&mut command);
    command
}

fn read_repository_bundle(path: &Path) -> Result<Vec<u8>> {
    let metadata = path.symlink_metadata()?;
    ensure!(
        metadata.is_file()
            && !metadata.file_type().is_symlink()
            && metadata.len() > 0
            && metadata.len() <= 16 * 1024 * 1024,
        "repository.bundle_limit"
    );
    Ok(std::fs::read(path)?)
}
#[cfg(target_os = "linux")]
async fn repository_bundle(sha: &str) -> Result<()> {
    ensure!(
        Path::new("/.dockerenv").is_file() && zen_agent_domain::valid_repository_sha(sha),
        "repository.invalid_commit"
    );
    let repo = Path::new("/workspace/repo");
    ensure!(
        repo.join(".git").symlink_metadata()?.is_dir()
            && !repo.join(".git/objects/info/alternates").exists()
            && !repo.join(".git/shallow").exists(),
        "repository.shared_or_shallow_denied"
    );
    let temporary_root = Path::new("/tmp").join(format!("zen-candidate-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&temporary_root)?;
    let temporary = temporary_root.join("candidate.bundle");
    let result = async {
        // Give the requested object a fixed ref in a throwaway bare directory.
        // This neither changes Session HEAD/refs nor includes unrelated refs.
        let export = temporary_root.join("export.git");
        prepare_repository_bundle_export(repo, &export, sha)?;
        let mut command = repository_bundle_command(&export, &temporary);
        command.process_group(0);
        unsafe {
            command.pre_exec(|| {
                let limit = libc::rlimit {
                    rlim_cur: 16 * 1024 * 1024,
                    rlim_max: 16 * 1024 * 1024,
                };
                if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let status =
            tokio::time::timeout(std::time::Duration::from_secs(40), command.status()).await??;
        ensure!(status.success(), "repository.bundle_export_failed");
        let bytes = read_repository_bundle(&temporary)?;
        std::io::stdout().write_all(&bytes)?;
        Ok(())
    }
    .await;
    let _ = std::fs::remove_dir_all(&temporary_root);
    result
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if std::env::args().skip(1).collect::<Vec<_>>() == ["--measure"] {
        if !Path::new("/.dockerenv").is_file() {
            std::process::exit(70);
        }
        let measured =
            zen_agent_adapters::workspace_meter::measure_workspace(Path::new("/workspace"));
        if measured
            .and_then(|bytes| {
                serde_json::to_writer(
                    std::io::stdout(),
                    &zen_agent_adapters::workspace_meter::WorkspaceStorageMeasurement { bytes },
                )?;
                Ok(())
            })
            .is_err()
        {
            std::process::exit(70);
        }
        return;
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--repository-bundle") {
        #[cfg(target_os = "linux")]
        if args.len() == 2 && repository_bundle(&args[1]).await.is_ok() {
            return;
        }
        std::process::exit(70);
    }
    if matches!(
        args.first().map(String::as_str),
        Some("--export-info" | "--export")
    ) {
        #[cfg(target_os = "linux")]
        if (args[0] == "--export-info" && args.len() == 2
            || args[0] == "--export" && args.len() == 3)
            && zen_agent_adapters::workspace_export::run_export(
                &args[1],
                args.get(2).map(String::as_str),
            )
            .is_ok()
        {
            return;
        }
        std::process::exit(70);
    }
    if args.first().map(String::as_str) == Some("--stdio-bridge") {
        if args.len() != 2 || !Path::new("/.dockerenv").is_file() {
            std::process::exit(70);
        }
        let limits =
            zen_agent_sandbox_protocol::ProtocolLimits::new(65536, 1048576, 1048576, 16777216)
                .unwrap();
        if zen_agent_sandbox_protocol::run_image_bridge(
            tokio::io::stdin(),
            tokio::io::stdout(),
            Path::new(&args[1]),
            limits,
        )
        .await
        .is_err()
        {
            std::process::exit(70);
        }
        return;
    }
    if !args.is_empty() {
        std::process::exit(70);
    }
    let result = match run().await {
        Ok(value) => value,
        Err(error) => ToolExecutionResult::failed_with_evidence(
            error.to_string(),
            serde_json::json!({"state":"failed","reason_code":error.to_string()}).to_string(),
        ),
    };
    if serde_json::to_writer(std::io::stdout(), &result).is_err()
        || std::io::stdout().flush().is_err()
    {
        std::process::exit(70);
    }
}

#[cfg(test)]
mod process_boundary_tests {
    use super::*;

    #[test]
    fn session_process_command_preserves_literal_arguments_and_closed_environment() {
        let argv = vec!["/usr/bin/git".into(), "literal ; shell-like text".into()];
        let command = session_process_command(&argv, 65536).unwrap();
        let command = command.as_std();
        assert_eq!(command.get_program(), std::ffi::OsStr::new("/usr/bin/git"));
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec![std::ffi::OsStr::new("literal ; shell-like text")]
        );
        assert_eq!(command.get_current_dir(), Some(Path::new("/workspace")));
        let environment = command
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.unwrap().to_string_lossy().into_owned(),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(
            environment,
            [
                ("PATH", "/usr/local/bin:/usr/bin:/bin"),
                ("HOME", "/tmp"),
                ("LANG", "C.UTF-8"),
                ("GIT_CONFIG_NOSYSTEM", "1"),
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_ATTR_NOSYSTEM", "1"),
                ("GIT_TERMINAL_PROMPT", "0"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
        );
    }

    #[test]
    fn session_process_command_rejects_invalid_budgets_before_launch() {
        for limit in [0, 1024 * 1024 + 1, usize::MAX] {
            assert!(session_process_command(&["/bin/sh".into()], limit).is_err());
        }
        assert!(session_process_command(&[], 1).is_err());
        for limit in [1, 1024 * 1024] {
            assert!(session_process_command(&["/bin/sh".into()], limit).is_ok());
        }
    }

    #[test]
    fn session_extension_paths_cannot_escape_the_verified_root() {
        for path in [
            "",
            "/absolute",
            "../escape",
            "a/../escape",
            "a/./b",
            "a//b",
            "C:/escape",
            "a\\b",
        ] {
            assert!(plain_relative(path).is_err(), "{path}");
        }
        assert!(plain_relative("bin/tool").is_ok());
    }

    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn session_worker_refuses_host_before_reading_or_executing_request() {
        assert_eq!(
            run().await.unwrap_err().to_string(),
            "session.worker_container_required"
        );
    }

    #[tokio::test]
    async fn session_environment_clears_secrets_in_real_child() {
        let mut command = tokio::process::Command::new(std::env::current_exe().unwrap());
        command
            .env("ZEN_SESSION_WORKER_SECRET", "must-not-inherit")
            .env("GIT_CONFIG_COUNT", "99");
        configure_session_environment(&mut command);
        command.env("ZEN_SESSION_WORKER_PROBE", "1");
        let result = command
            .args([
                "--exact",
                "session_worker::process_boundary_tests::session_environment_child_probe",
                "--nocapture",
            ])
            .output()
            .await
            .unwrap();
        assert!(
            result.status.success(),
            "{} stderr={}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(String::from_utf8_lossy(&result.stdout).contains("SESSION_ENVIRONMENT_VERIFIED"));
    }

    #[test]
    fn session_environment_child_probe() {
        if std::env::var("ZEN_SESSION_WORKER_PROBE").as_deref() != Ok("1") {
            return;
        }
        assert!(std::env::var_os("ZEN_SESSION_WORKER_SECRET").is_none());
        assert!(std::env::var_os("GIT_CONFIG_COUNT").is_none());
        assert_eq!(
            std::env::var("PATH").unwrap(),
            "/usr/local/bin:/usr/bin:/bin"
        );
        assert_eq!(std::env::var("HOME").unwrap(), "/tmp");
        assert_eq!(std::env::var("LANG").unwrap(), "C.UTF-8");
        println!("SESSION_ENVIRONMENT_VERIFIED");
    }
    #[test]
    fn repository_bundle_command_uses_fixed_git_argv_and_environment() {
        let export = Path::new("export ; literal.git");
        let output = Path::new("candidate ; literal.bundle");
        let command = repository_bundle_command(export, output);
        let command = command.as_std();
        assert_eq!(command.get_program(), std::ffi::OsStr::new("/usr/bin/git"));
        let mut expected: Vec<std::ffi::OsString> = [
            "--no-pager",
            "--no-replace-objects",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "protocol.allow=never",
            "bundle",
            "create",
        ]
        .into_iter()
        .map(Into::into)
        .collect();
        expected.extend([
            output.as_os_str().to_owned(),
            "refs/heads/candidate".into(),
            "--".into(),
        ]);
        assert_eq!(
            command.get_args().map(|a| a.to_owned()).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(command.get_current_dir(), Some(export));
        assert_eq!(
            command
                .get_envs()
                .map(|(k, v)| (
                    k.to_string_lossy().into_owned(),
                    v.unwrap().to_string_lossy().into_owned()
                ))
                .collect::<std::collections::BTreeMap<_, _>>(),
            [
                ("PATH", "/usr/bin:/bin"),
                ("HOME", "/tmp"),
                ("GIT_CONFIG_NOSYSTEM", "1"),
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_ATTR_NOSYSTEM", "1")
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect()
        );
    }

    #[test]
    fn repository_bundle_staging_binds_one_sha_without_changing_source_refs() {
        let root = tempfile::tempdir().unwrap();
        let repo = root.path().join("repo");
        std::fs::create_dir_all(repo.join(".git/refs/heads")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), b"ref: refs/heads/original\n").unwrap();
        std::fs::write(repo.join(".git/refs/heads/original"), b"preserve\n").unwrap();
        for length in [40, 64] {
            let sha = "a".repeat(length);
            let export = root.path().join(format!("export-{length}.git"));
            prepare_repository_bundle_export(&repo, &export, &sha).unwrap();
            assert_eq!(
                std::fs::read_to_string(export.join("HEAD")).unwrap(),
                "ref: refs/heads/candidate\n"
            );
            assert_eq!(
                std::fs::read_to_string(export.join("refs/heads/candidate")).unwrap(),
                format!("{sha}\n")
            );
            assert_eq!(
                std::fs::read_to_string(export.join("objects/info/alternates")).unwrap(),
                format!("{}\n", repo.join(".git/objects").display())
            );
            let config = std::fs::read_to_string(export.join("config")).unwrap();
            assert_eq!(config.contains("objectformat = sha256"), length == 64);
            assert_eq!(
                std::fs::read_to_string(repo.join(".git/HEAD")).unwrap(),
                "ref: refs/heads/original\n"
            );
            assert_eq!(
                std::fs::read_to_string(repo.join(".git/refs/heads/original")).unwrap(),
                "preserve\n"
            );
        }
    }

    #[test]
    fn repository_bundle_staging_rejects_invalid_identity_before_writing() {
        let root = tempfile::tempdir().unwrap();
        for sha in [
            "",
            "HEAD",
            "--all",
            "../escape",
            "a\nrefs/heads/extra",
            &"A".repeat(40),
            &"a".repeat(39),
        ] {
            let export = root.path().join("must-not-exist");
            assert!(prepare_repository_bundle_export(root.path(), &export, sha).is_err());
            assert!(!export.exists());
        }
    }

    #[test]
    fn repository_bundle_bytes_reject_empty_directories_and_oversize() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("candidate.bundle");
        assert!(read_repository_bundle(&path).is_err());
        assert!(read_repository_bundle(root.path()).is_err());
        std::fs::write(&path, []).unwrap();
        assert!(read_repository_bundle(&path).is_err());
        std::fs::write(&path, b"bundle").unwrap();
        assert_eq!(read_repository_bundle(&path).unwrap(), b"bundle");
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(16 * 1024 * 1024 + 1).unwrap();
        assert!(read_repository_bundle(&path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn repository_bundle_bytes_reject_symlink() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source.bundle");
        let link = root.path().join("link.bundle");
        std::fs::write(&source, b"bundle").unwrap();
        std::os::unix::fs::symlink(&source, &link).unwrap();
        assert!(read_repository_bundle(&link).is_err());
    }
    #[tokio::test]
    async fn repository_bundle_environment_clears_secrets_in_real_child() {
        let mut command = tokio::process::Command::new(std::env::current_exe().unwrap());
        command
            .env("ZEN_REPOSITORY_BUNDLE_SECRET", "must-not-inherit")
            .env("GIT_CONFIG_COUNT", "99");
        configure_repository_bundle_environment(&mut command);
        command.env("ZEN_REPOSITORY_ENV_PROBE", "1");
        let result = command
            .args([
                "--exact",
                "session_worker::process_boundary_tests::repository_bundle_environment_child_probe",
                "--nocapture",
            ])
            .output()
            .await
            .unwrap();
        assert!(
            result.status.success(),
            "{} stderr={}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(String::from_utf8_lossy(&result.stdout).contains("REPOSITORY_ENVIRONMENT_VERIFIED"));
    }

    #[test]
    fn repository_bundle_environment_child_probe() {
        if std::env::var("ZEN_REPOSITORY_ENV_PROBE").as_deref() != Ok("1") {
            return;
        }
        assert!(std::env::var_os("ZEN_REPOSITORY_BUNDLE_SECRET").is_none());
        assert!(std::env::var_os("GIT_CONFIG_COUNT").is_none());
        assert_eq!(std::env::var("PATH").unwrap(), "/usr/bin:/bin");
        assert_eq!(std::env::var("HOME").unwrap(), "/tmp");
        println!("REPOSITORY_ENVIRONMENT_VERIFIED");
    }
}
