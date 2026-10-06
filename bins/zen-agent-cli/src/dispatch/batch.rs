use std::future::Future;

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use super::CommandResult;
use crate::output::{CliError, ErrorCategory};

#[derive(Debug, Clone, PartialEq)]
pub struct BatchItem {
    pub input_index: usize,
    pub result: CommandResult,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BatchSummary {
    pub total: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub first_failure_index: Option<usize>,
    pub first_failure_category: Option<ErrorCategory>,
    pub aborted: bool,
    pub remaining: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BatchOutcome {
    pub items: Vec<BatchItem>,
    pub summary: BatchSummary,
    pub final_error: Option<CliError>,
}

pub async fn run_ordered_batch<I, F, Fut>(
    inputs: I,
    cancellation: &CancellationToken,
    mut execute: F,
) -> BatchOutcome
where
    I: IntoIterator<Item = String>,
    F: FnMut(usize, String) -> Fut,
    Fut: Future<Output = CommandResult>,
{
    let inputs = inputs
        .into_iter()
        .filter(|input| !input.trim().is_empty())
        .collect::<Vec<_>>();
    let total = inputs.len();
    if total == 0 {
        return BatchOutcome {
            items: Vec::new(),
            summary: BatchSummary {
                total: 0,
                succeeded: 0,
                failed: 0,
                first_failure_index: None,
                first_failure_category: None,
                aborted: false,
                remaining: 0,
            },
            final_error: Some(CliError::usage(
                "EMPTY_BATCH",
                "batch input contains no non-blank items",
            )),
        };
    }

    let mut items = Vec::with_capacity(total);
    let mut succeeded = 0;
    let mut failed = 0;
    let mut first_failure_index = None;
    let mut first_failure_category = None;
    let mut first_error = None;
    let mut aborted = false;

    for (input_index, input) in inputs.into_iter().enumerate() {
        if cancellation.is_cancelled() {
            aborted = true;
            break;
        }
        let result = tokio::select! {
            biased;
            // Retain an already completed item even when it also raised cancellation.
            result = execute(input_index, input) => result,
            _ = cancellation.cancelled() => { aborted = true; break; },
        };
        match &result {
            Ok(_) => succeeded += 1,
            Err(error) => {
                failed += 1;
                if first_failure_index.is_none() {
                    first_failure_index = Some(input_index);
                    first_failure_category = Some(error.category);
                    first_error = Some(error.clone());
                }
            }
        }
        items.push(BatchItem {
            input_index,
            result,
        });
        if cancellation.is_cancelled() {
            aborted = true;
            break;
        }
    }

    let remaining = total.saturating_sub(items.len());
    BatchOutcome {
        items,
        summary: BatchSummary {
            total,
            succeeded,
            failed,
            first_failure_index,
            first_failure_category,
            aborted,
            remaining,
        },
        final_error: if aborted {
            Some(CliError::cancelled())
        } else {
            first_error
        },
    }
}
