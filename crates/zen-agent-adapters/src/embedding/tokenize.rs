use anyhow::{anyhow, ensure, Result};
use tokenizers::Tokenizer;
use zen_agent_domain::EmbeddingChunk;
pub(super) fn chunk_memory(tokenizer: &Tokenizer, content: &str) -> Result<Vec<EmbeddingChunk>> {
    ensure!(
        !content.trim().is_empty() && content.len() <= 64 * 1024,
        "semantic.source_budget_exceeded"
    );
    let encoding = tokenizer
        .encode(content, false)
        .map_err(|_| anyhow!("semantic.tokenizer_failed"))?;
    let offsets = encoding.get_offsets();
    ensure!(!offsets.is_empty(), "semantic.tokenizer_empty");
    let mut chunks = Vec::new();
    let mut start = 0;
    loop {
        ensure!(chunks.len() < 16, "semantic.window_capacity_exceeded");
        let end = (start + 448).min(offsets.len());
        let begin_byte = if start == 0 { 0 } else { offsets[start].0 };
        let end_byte = if end == offsets.len() {
            content.len()
        } else {
            offsets[end - 1].1
        };
        ensure!(
            begin_byte < end_byte
                && content.is_char_boundary(begin_byte)
                && content.is_char_boundary(end_byte),
            "semantic.tokenizer_offsets_invalid"
        );
        chunks.push(EmbeddingChunk {
            text: content[begin_byte..end_byte].into(),
            start_byte: begin_byte as u32,
            end_byte: end_byte as u32,
        });
        if end == offsets.len() {
            break;
        }
        start = end - 32;
    }
    Ok(chunks)
}
pub(super) fn pool_hidden(data: &[f32], mask: &[i64], dimensions: usize) -> Result<Vec<f32>> {
    ensure!(
        dimensions == 384
            && data.len() == mask.len() * dimensions
            && mask.iter().all(|m| *m == 0 || *m == 1),
        "semantic.output_shape_invalid"
    );
    ensure!(
        data.iter().all(|v| v.is_finite()),
        "semantic.vector_nonfinite"
    );
    let count = mask.iter().sum::<i64>();
    ensure!(count > 0, "semantic.empty_attention_mask");
    let mut vector = vec![0_f32; dimensions];
    for (token, active) in data.chunks_exact(dimensions).zip(mask) {
        if *active == 1 {
            for (value, hidden) in vector.iter_mut().zip(token) {
                *value += *hidden / count as f32;
            }
        }
    }
    let norm = vector
        .iter()
        .map(|v| f64::from(*v).powi(2))
        .sum::<f64>()
        .sqrt();
    ensure!(
        norm.is_finite() && norm > 0.,
        "semantic.vector_norm_invalid"
    );
    for value in &mut vector {
        *value = (f64::from(*value) / norm) as f32;
    }
    zen_agent_domain::validate_vector(&vector, 384)?;
    Ok(vector)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedding_pooling_ignores_padding_and_rejects_invalid_output() {
        let mut data = vec![0.; 3 * 384];
        data[0] = 2.;
        data[384] = 2.;
        data[2 * 384 + 1] = 100.;
        let vector = pool_hidden(&data, &[1, 1, 0], 384).unwrap();
        assert!((vector[0] - 1.).abs() < 1e-6);
        assert_eq!(vector[1], 0.);
        assert!(pool_hidden(&data, &[0, 0, 0], 384).is_err());
        data[0] = f32::NAN;
        assert!(pool_hidden(&data, &[1, 1, 0], 384).is_err());
    }
}
