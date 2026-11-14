use super::{
    identity::verify_model,
    runtime::{BoundedWorker, NativeRunner, RunCancellation},
    tokenize::{chunk_memory, pool_hidden},
    EmbeddingRuntimeStatus,
};
use anyhow::{anyhow, ensure, Result};
use ort::{
    session::{RunOptions, Session, SessionInputValue},
    value::Tensor,
};
use std::{
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc, Mutex, OnceLock},
    time::Instant,
};
use tokenizers::{Tokenizer, TruncationParams};
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{
    EmbeddingBatch, EmbeddingChunk, EmbeddingIdentity, EmbeddingPurpose, EmbeddingRequest,
};
use zen_agent_ports::EmbeddingPort;

pub struct LocalOnnxEmbedding {
    identity: EmbeddingIdentity,
    tokenizer: Tokenizer,
    worker: BoundedWorker,
}
static RUNTIME_PATH: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
impl LocalOnnxEmbedding {
    pub fn load(root: &Path, manifest: &Path) -> Result<Self> {
        let verified = verify_model(root, manifest)?;
        {
            let mut loaded = RUNTIME_PATH
                .get_or_init(|| Mutex::new(None))
                .lock()
                .unwrap();
            if let Some(path) = &*loaded {
                ensure!(*path == verified.library, "semantic.runtime_path_changed");
            } else {
                ort::init_from(verified.library.display().to_string())
                    .with_telemetry(false)
                    .commit()
                    .map_err(|_| anyhow!("semantic.runtime_abi_invalid"))?;
                *loaded = Some(verified.library.clone());
            }
        }
        let session = Session::builder()
            .and_then(|b| b.with_intra_threads(2))
            .and_then(|b| b.with_inter_threads(1))
            .and_then(|b| b.commit_from_file(verified.root.join("model.onnx")))
            .map_err(|_| anyhow!("semantic.model_load_failed"))?;
        let mut tokenizer = Tokenizer::from_file(verified.root.join("tokenizer.json"))
            .map_err(|_| anyhow!("semantic.tokenizer_invalid"))?;
        tokenizer
            .with_truncation(None)
            .map_err(|_| anyhow!("semantic.tokenizer_invalid"))?;
        let pad_id = tokenizer.get_padding().map_or(1, |p| p.pad_id);
        tokenizer.with_padding(None);
        let worker = BoundedWorker::start(
            verified.identity.clone(),
            Box::new(OnnxRunner {
                session,
                tokenizer: tokenizer.clone(),
                pad_id,
            }),
        );
        Ok(Self {
            identity: verified.identity,
            tokenizer,
            worker,
        })
    }
    pub fn status(&self) -> EmbeddingRuntimeStatus {
        self.worker.status()
    }
    pub fn chunk_memory(&self, content: &str) -> Result<Vec<EmbeddingChunk>> {
        chunk_memory(&self.tokenizer, content)
    }
}
#[async_trait::async_trait]
impl EmbeddingPort for LocalOnnxEmbedding {
    fn metered_input_token_limit(&self) -> Option<u32> {
        Some(512)
    }
    async fn embed_with_usage(
        &self,
        input: EmbeddingRequest,
        deadline: Instant,
        cancel: CancellationToken,
    ) -> Result<(EmbeddingBatch, Option<u64>)> {
        let prefix = match input.purpose {
            EmbeddingPurpose::Query => "query: ",
            EmbeddingPurpose::Passage => "passage: ",
        };
        // Same tokenizer, prefix, special tokens and query truncation as the
        // native worker. The public tokenizer has truncation/padding disabled.
        let mut tokens = 0_u64;
        for text in &input.texts {
            let length = self
                .tokenizer
                .encode(format!("{prefix}{text}"), true)
                .map_err(|_| anyhow!("semantic.tokenizer_failed"))?
                .len();
            let used = if input.purpose == EmbeddingPurpose::Query {
                length.min(512)
            } else {
                length
            };
            tokens = tokens
                .checked_add(used as u64)
                .ok_or_else(|| anyhow!("semantic.input_budget_exceeded"))?;
        }
        let batch = self.worker.embed(input, deadline, cancel).await?;
        Ok((batch, Some(tokens)))
    }

    fn identity(&self) -> &EmbeddingIdentity {
        &self.identity
    }
    fn is_available(&self) -> bool {
        let status = self.worker.status();
        !status.unhealthy && !status.closing
    }
    fn chunk_passage(&self, text: &str) -> Result<Vec<EmbeddingChunk>> {
        self.chunk_memory(text)
    }
    async fn embed(
        &self,
        input: EmbeddingRequest,
        deadline: Instant,
        cancel: CancellationToken,
    ) -> Result<EmbeddingBatch> {
        self.worker.embed(input, deadline, cancel).await
    }
    async fn shutdown(&self, deadline: Instant) -> Result<()> {
        self.worker.shutdown(deadline).await
    }
}
struct OnnxRunner {
    session: Session,
    tokenizer: Tokenizer,
    pad_id: u32,
}
impl NativeRunner for OnnxRunner {
    fn run(
        &mut self,
        input: &EmbeddingRequest,
        control: &RunCancellation,
    ) -> Result<Vec<Vec<f32>>> {
        // This tokenizer belongs to the single native worker. Reconfigure it
        // in place; cloning the full multilingual vocabulary dominates short calls.
        let truncation = if input.purpose == EmbeddingPurpose::Query {
            Some(TruncationParams {
                max_length: 512,
                ..Default::default()
            })
        } else {
            None
        };
        self.tokenizer
            .with_truncation(truncation)
            .map_err(|_| anyhow!("semantic.tokenizer_invalid"))?;
        let prefix = match input.purpose {
            EmbeddingPurpose::Query => "query: ",
            EmbeddingPurpose::Passage => "passage: ",
        };
        let encoded = input
            .texts
            .iter()
            .map(|text| {
                self.tokenizer
                    .encode(format!("{prefix}{text}"), true)
                    .map_err(|_| anyhow!("semantic.tokenizer_failed"))
            })
            .collect::<Result<Vec<_>>>()?;
        let length = encoded.iter().map(|e| e.len()).max().unwrap_or(0);
        let batch = encoded.len();
        ensure!(
            (1..=512).contains(&length),
            "semantic.input_token_budget_exceeded"
        );
        let mut ids = vec![i64::from(self.pad_id); batch * length];
        let mut mask = vec![0_i64; batch * length];
        for (row, encoding) in encoded.iter().enumerate() {
            for (i, id) in encoding.get_ids().iter().enumerate() {
                ids[row * length + i] = i64::from(*id);
                mask[row * length + i] = i64::from(encoding.get_attention_mask()[i]);
            }
        }
        let mut values: Vec<(String, SessionInputValue<'static>)> = vec![
            (
                "input_ids".into(),
                Tensor::from_array(([batch, length], ids.into_boxed_slice()))?.into(),
            ),
            (
                "attention_mask".into(),
                Tensor::from_array(([batch, length], mask.clone().into_boxed_slice()))?.into(),
            ),
        ];
        if self
            .session
            .inputs
            .iter()
            .any(|i| i.name == "token_type_ids")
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
            values.len() == self.session.inputs.len(),
            "semantic.model_inputs_invalid"
        );
        let options = Arc::new(RunOptions::new()?);
        {
            *control.options.lock().unwrap() = Some(options.clone());
        }
        if control.cancelled.load(Ordering::SeqCst) {
            options.terminate()?;
        }
        let outputs = self
            .session
            .run_with_options(values, &*options)
            .map_err(|_| anyhow!("semantic.native_run_failed"))?;
        let (shape, data) = outputs[0].try_extract_tensor::<f32>()?;
        ensure!(
            shape.as_ref() == [batch as i64, length as i64, 384],
            "semantic.output_shape_invalid"
        );
        (0..batch)
            .map(|row| {
                pool_hidden(
                    &data[row * length * 384..(row + 1) * length * 384],
                    &mask[row * length..(row + 1) * length],
                    384,
                )
            })
            .collect()
    }
}
