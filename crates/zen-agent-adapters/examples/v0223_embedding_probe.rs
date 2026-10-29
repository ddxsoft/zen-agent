//! Standalone M0 feasibility experiment. Never invoked by production requests.
#[path = "support/v0223_probe_slot.rs"]
mod probe_slot;
use anyhow::{anyhow, ensure, Context, Result};
use ort::{
    session::{RunOptions, Session, SessionInputValue},
    value::Tensor,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    path::{Component, Path, PathBuf},
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use tokenizers::{Tokenizer, TruncationParams};

#[derive(Deserialize)]
struct Artifact {
    path: String,
    sha256: String,
}
#[derive(Deserialize)]
struct Runtime {
    platform: String,
    files: Vec<Artifact>,
}
#[derive(Deserialize)]
struct Manifest {
    model_id: String,
    revision: String,
    dimension: usize,
    max_tokens: usize,
    intra_op_threads: usize,
    onnxruntime_version: String,
    artifacts: Vec<Artifact>,
    runtime_archives: Vec<Runtime>,
}

fn digest(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("artifact.missing: {}", path.display()))?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn verify_file(root: &Path, relative: &str, expected: &str) -> Result<()> {
    ensure!(
        !relative.is_empty()
            && !relative.contains('\\')
            && Path::new(relative)
                .components()
                .all(|c| matches!(c, Component::Normal(_))),
        "artifact.invalid_path"
    );
    let path = root.join(relative);
    ensure!(
        !std::fs::symlink_metadata(&path)
            .with_context(|| format!("artifact.missing_or_unreadable: {relative}"))?
            .file_type()
            .is_symlink(),
        "artifact.symlink"
    );
    ensure!(
        path.canonicalize()?.starts_with(root.canonicalize()?),
        "artifact.outside_root"
    );
    ensure!(
        digest(&path)? == expected,
        "artifact.digest_mismatch: {relative}"
    );
    Ok(())
}

fn inputs(
    session: &Session,
    ids: Vec<i64>,
    mask: Vec<i64>,
    batch: usize,
    length: usize,
) -> Result<Vec<(String, SessionInputValue<'static>)>> {
    let mut values = vec![
        (
            "input_ids".into(),
            Tensor::from_array(([batch, length], ids.into_boxed_slice()))?.into(),
        ),
        (
            "attention_mask".into(),
            Tensor::from_array(([batch, length], mask.into_boxed_slice()))?.into(),
        ),
    ];
    if session
        .inputs
        .iter()
        .any(|input| input.name == "token_type_ids")
    {
        values.push((
            "token_type_ids".into(),
            Tensor::from_array((
                [batch, length],
                vec![0_i64; batch * length].into_boxed_slice(),
            ))?
            .into(),
        ));
    }
    ensure!(
        values.len() == session.inputs.len(),
        "unexpected model inputs"
    );
    Ok(values)
}

fn embed(
    session: &mut Session,
    tokenizer: &Tokenizer,
    text: &str,
    dimension: usize,
) -> Result<Vec<f32>> {
    let encoding = tokenizer
        .encode(text, true)
        .map_err(|e| anyhow!("tokenize: {e}"))?;
    let length = encoding.len();
    ensure!(length <= 512 && length > 0, "invalid token length");
    let mask: Vec<i64> = encoding
        .get_attention_mask()
        .iter()
        .map(|v| i64::from(*v))
        .collect();
    let values = inputs(
        session,
        encoding.get_ids().iter().map(|v| i64::from(*v)).collect(),
        mask.clone(),
        1,
        length,
    )?;
    let outputs = session.run(values)?;
    let (shape, data) = outputs[0].try_extract_tensor::<f32>()?;
    ensure!(
        shape.as_ref() == [1, length as i64, dimension as i64],
        "unexpected hidden state shape: {shape:?}"
    );
    let count = mask.iter().sum::<i64>() as f32;
    ensure!(count > 0., "empty attention mask");
    let mut vector = vec![0_f32; dimension];
    for (token, active) in data.chunks_exact(dimension).zip(mask) {
        for (value, hidden) in vector.iter_mut().zip(token) {
            *value += hidden * active as f32 / count;
        }
    }
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    ensure!(norm.is_finite() && norm > 0., "invalid embedding norm");
    for value in &mut vector {
        *value /= norm;
    }
    ensure!(
        vector.len() == 384 && vector.iter().all(|v| v.is_finite()),
        "invalid embedding"
    );
    ensure!(
        (vector.iter().map(|v| v * v).sum::<f32>().sqrt() - 1.).abs() < 1e-3,
        "not normalized"
    );
    Ok(vector)
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn peak_rss_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        return std::fs::read_to_string("/proc/self/status")
            .ok()?
            .lines()
            .find_map(|line| {
                line.strip_prefix("VmHWM:")?
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
                    .map(|v| v * 1024)
            });
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Threading::GetCurrentProcess,
        };
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, size) } == 0 {
            return None;
        }
        Some(counters.PeakWorkingSetSize as u64)
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

fn main() -> Result<()> {
    let started = Instant::now();
    let mut args = std::collections::BTreeMap::new();
    let mut iter = std::env::args().skip(1);
    while let Some(key) = iter.next() {
        ensure!(
            ["--artifact-dir", "--manifest", "--output"].contains(&key.as_str()),
            "unknown argument: {key}"
        );
        let value = iter.next().context("missing argument value")?;
        ensure!(args.insert(key, value).is_none(), "duplicate argument");
    }
    let argument = |key: &str| {
        args.get(key)
            .map(PathBuf::from)
            .with_context(|| format!("missing {key}"))
    };
    let root = argument("--artifact-dir")?;
    let manifest_path = argument("--manifest")?;
    let output = argument("--output")?;
    let manifest: Manifest = serde_json::from_slice(&std::fs::read(&manifest_path)?)?;
    ensure!(
        manifest.model_id == "intfloat/multilingual-e5-small" && manifest.revision.len() == 40,
        "unexpected identity"
    );
    ensure!(
        manifest.dimension == 384
            && manifest.max_tokens == 512
            && manifest.intra_op_threads == 2
            && manifest.onnxruntime_version == "1.22.0",
        "unexpected inference contract"
    );
    ensure!(
        manifest.artifacts.iter().any(|a| a.path == "model.onnx")
            && manifest
                .artifacts
                .iter()
                .any(|a| a.path == "tokenizer.json"),
        "required artifacts missing from lock"
    );
    for file in &manifest.artifacts {
        verify_file(&root, &file.path, &file.sha256)?;
    }
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let runtime = manifest
        .runtime_archives
        .iter()
        .find(|r| r.platform == platform)
        .context("unsupported platform")?;
    for file in &runtime.files {
        verify_file(&root, &file.path, &file.sha256)?;
    }
    let library = runtime
        .files
        .iter()
        .find(|f| {
            f.path.ends_with("/onnxruntime.dll") || f.path.ends_with("/libonnxruntime.so.1.22.0")
        })
        .context("runtime library missing from lock")?;
    let verified_ms = started.elapsed().as_millis();
    // No download/fetch features are linked. Only locked local files are loaded.
    ort::init_from(
        root.join(&library.path)
            .canonicalize()?
            .display()
            .to_string(),
    )
    .with_telemetry(false)
    .commit()?;
    let mut session = Session::builder()?
        .with_intra_threads(2)?
        .with_inter_threads(1)?
        .commit_from_file(root.join("model.onnx"))?;
    let loaded_ms = started.elapsed().as_millis();
    let mut tokenizer =
        Tokenizer::from_file(root.join("tokenizer.json")).map_err(|e| anyhow!("tokenizer: {e}"))?;
    tokenizer
        .with_truncation(Some(TruncationParams {
            max_length: 512,
            ..Default::default()
        }))
        .map_err(|e| anyhow!("truncation: {e}"))?;
    let unrelated = embed(
        &mut session,
        &tokenizer,
        "passage: 海豚生活在海洋里，使用回声定位寻找鱼群。",
        manifest.dimension,
    )?;
    let pairs = [
        (
            "我想找回以前聊过的话",
            "用户希望检索之前的会话记录并读取原始消息。",
        ),
        (
            "不要向网络发送我的私人资料",
            "本地记忆正文不得传输给外部服务。",
        ),
        (
            "Rust source_digest 要核对什么",
            "source_digest 用于检查 Rust 记忆来源内容是否被修改。",
        ),
        (
            "SQLite database 的旧对话在哪里查",
            "Historical conversation messages can be searched in the SQLite event store.",
        ),
    ];
    let mut scores = Vec::new();
    for (query, passage) in pairs {
        let began = Instant::now();
        let q = embed(
            &mut session,
            &tokenizer,
            &format!("query: {query}"),
            manifest.dimension,
        )?;
        let p = embed(
            &mut session,
            &tokenizer,
            &format!("passage: {passage}"),
            manifest.dimension,
        )?;
        let same = cosine(&q, &p);
        let other = cosine(&q, &unrelated);
        ensure!(
            same > other,
            "semantic ordering failed: {query}: {same} <= {other}"
        );
        scores.push(serde_json::json!({"query":query,"passage":passage,"same":same,"unrelated":other,
            "dimension":q.len(),"norm":q.iter().map(|v| v*v).sum::<f32>().sqrt(),"elapsed_ms":began.elapsed().as_millis()}));
    }
    // A second unrelated control prevents one lucky positive comparison.
    let a = embed(
        &mut session,
        &tokenizer,
        "query: 怎样删除已经过时的记忆记录",
        manifest.dimension,
    )?;
    let b = embed(
        &mut session,
        &tokenizer,
        "passage: 过期的记忆应删除或归档，更新检索索引。",
        manifest.dimension,
    )?;
    let c = embed(
        &mut session,
        &tokenizer,
        "passage: 巧克力蛋糕可以加入鸡蛋和牛奶。",
        manifest.dimension,
    )?;
    ensure!(
        cosine(&a, &b) > cosine(&a, &c),
        "second unrelated control failed"
    );

    let long = tokenizer
        .encode(
            format!("query: {}", "检索旧会话并核对来源。".repeat(512)),
            true,
        )
        .map_err(|e| anyhow!("long tokenizer: {e}"))?;
    ensure!(long.len() == 512, "long input was not truncated to budget");
    let long_ids: Vec<i64> = long.get_ids().iter().map(|v| i64::from(*v)).collect();
    let baseline = inputs(&session, long_ids.repeat(4), vec![1; 4 * 512], 4, 512)?;
    let begin = Instant::now();
    drop(session.run(baseline)?);
    let long_baseline_ms = begin.elapsed().as_millis();
    ensure!(
        long_baseline_ms > 20,
        "long control too fast to prove in-flight cancellation"
    );
    let values = inputs(&session, long_ids.repeat(16), vec![1; 16 * 512], 16, 512)?;
    let options = Arc::new(RunOptions::new()?);
    let slot = Arc::new(probe_slot::ProbeSlot::default());
    ensure!(slot.acquire(), "worker slot occupied");
    let native_slot = slot.clone();
    let native_options = options.clone();
    let (entered_tx, entered_rx) = mpsc::sync_channel(1);
    let (done_tx, done_rx) = mpsc::sync_channel(1);
    let worker = std::thread::spawn(move || {
        let _ = entered_tx.send(());
        let outcome = session.run_with_options(values, &*native_options);
        let error = outcome.err().map(|e| e.to_string());
        native_slot.finished();
        let _ = done_tx.send((error, Instant::now()));
    });
    entered_rx.recv_timeout(Duration::from_secs(5))?;
    std::thread::sleep(Duration::from_millis(20));
    let terminated = Instant::now();
    options.terminate()?;
    let (error, returned) = match done_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(done) => done,
        Err(error) => {
            slot.unhealthy();
            ensure!(!slot.acquire(), "unhealthy slot was released early");
            return Err(error).context("native cancellation stuck; process experiment fails");
        }
    };
    worker
        .join()
        .map_err(|_| anyhow!("native worker panicked"))?;
    ensure!(slot.close(Duration::from_secs(5)), "worker did not close");
    let error = error.context("native run completed before cancellation")?;
    ensure!(
        error.to_ascii_lowercase().contains("terminate"),
        "unexpected cancellation error: {error}"
    );
    let cancel_elapsed_ms = returned.saturating_duration_since(terminated).as_millis();
    let report = serde_json::json!({"schema_revision":1,"platform":platform,"actual_inference":true,
        "model_id":manifest.model_id,"model_revision":manifest.revision,"manifest_sha256":digest(&manifest_path)?,
        "model_sha256":digest(&root.join("model.onnx"))?,"tokenizer_sha256":digest(&root.join("tokenizer.json"))?,
        "runtime_sha256":library.sha256,"ort_build_info":ort::info(),"dimension":384,"max_tokens":512,
        "intra_op_threads":2,"execution_provider":"CPU","telemetry":false,"automatic_downloads":false,
        "verification_ms":verified_ms,"model_loaded_ms":loaded_ms,"pairs":scores,
        "second_control":{"same":cosine(&a,&b),"unrelated":cosine(&a,&c)},
        "long_baseline_ms":long_baseline_ms,"cancel_elapsed_ms":cancel_elapsed_ms,"cancel_error":error,
        "worker_joined":true,"peak_rss_bytes":peak_rss_bytes(),"total_elapsed_ms":started.elapsed().as_millis()});
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&output, serde_json::to_vec_pretty(&report)?)?;
    println!(
        "Qualified actual local inference and joined native cancellation: {}",
        output.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_and_corrupt_artifacts_before_inference() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let digest = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert!(verify_file(temp.path(), "tokenizer.json", digest).is_err());
        std::fs::write(temp.path().join("tokenizer.json"), b"")?;
        verify_file(temp.path(), "tokenizer.json", digest)?;
        std::fs::write(temp.path().join("model.onnx"), b"broken")?;
        assert!(verify_file(temp.path(), "model.onnx", digest).is_err());
        assert!(verify_file(temp.path(), "../outside", digest).is_err());
        Ok(())
    }
}
