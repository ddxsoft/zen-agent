use std::collections::HashMap;

use zen_agent_presentation::BlockId;

use super::ConversationBlock;

pub fn merge_reconciled_blocks(
    current: &[ConversationBlock],
    incoming: Vec<ConversationBlock>,
) -> Vec<ConversationBlock> {
    let mut merged = current.to_vec();
    let mut indices = merged
        .iter()
        .enumerate()
        .map(|(index, block)| (block.block_id().clone(), index))
        .collect::<HashMap<BlockId, usize>>();
    for block in incoming {
        match indices.get(block.block_id()).copied() {
            Some(index) if block.revision() > merged[index].revision() => merged[index] = block,
            Some(_) => {}
            None => {
                indices.insert(block.block_id().clone(), merged.len());
                merged.push(block);
            }
        }
    }
    merged
}
