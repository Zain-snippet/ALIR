use crate::{catalog, protocol::GpuBudget};
use anyhow::{Result, ensure};
use std::{collections::BTreeSet, ops::Range};

const MIB: u64 = 1024 * 1024;
pub const MAX_ADAPTERS: usize = 8;
pub const QWEN_LAYERS: usize = 28;

// Conservative estimates for the digest-pinned Qwen3 0.6B Q4_K_M.
// The primary owns the f32 embedding and quantized vocabulary projection.
const PRIMARY_BYTES: u64 = 768 * MIB;
const WORKSPACE_BYTES: u64 = 192 * MIB;
const LAYER_WEIGHTS_BYTES: u64 = 16 * MIB;

#[derive(Debug, PartialEq, Eq)]
pub struct Stage {
    pub layers: Range<usize>,
    pub bytes: u64,
}

pub fn validate(adapters: &[GpuBudget]) -> Result<()> {
    ensure!(
        (2..=MAX_ADAPTERS).contains(&adapters.len()),
        "Select between two and {MAX_ADAPTERS} GPUs"
    );
    let mut seen = BTreeSet::new();
    for adapter in adapters {
        let id = &adapter.adapter_id;
        let valid = id.split_once(':').is_some_and(|(high, low)| {
            [high, low]
                .iter()
                .all(|part| part.len() == 8 && part.bytes().all(|byte| byte.is_ascii_hexdigit()))
        });
        ensure!(
            valid && seen.insert(id.to_ascii_lowercase()),
            "Choose distinct Windows GPU adapters"
        );
        ensure!(
            adapter.memory_bytes > 0,
            "Each adapter needs a positive memory budget"
        );
    }
    Ok(())
}

pub fn plan(context: usize, adapters: &[GpuBudget]) -> Result<Vec<Stage>> {
    validate(adapters)?;
    catalog::validate_context(context)?;
    // Two caches, eight KV heads, 128 components, f32. Reserve a second copy
    // for cache growth and dtype conversion.
    let per_layer = LAYER_WEIGHTS_BYTES + context as u64 * 2 * 8 * 128 * 4 * 2;
    let overhead = |index: usize| WORKSPACE_BYTES + if index == 0 { PRIMARY_BYTES } else { 0 };
    let capacities: Vec<usize> = adapters
        .iter()
        .enumerate()
        .map(|(index, adapter)| {
            (adapter.memory_bytes.saturating_sub(overhead(index)) / per_layer)
                .min(QWEN_LAYERS as u64) as usize
        })
        .collect();
    for (adapter, capacity) in adapters.iter().zip(&capacities) {
        ensure!(
            *capacity > 0,
            "Adapter {} lacks the estimated memory for its stage. The first selected adapter also holds the embedding and output projection.",
            adapter.adapter_id
        );
    }
    ensure!(
        capacities.iter().sum::<usize>() >= QWEN_LAYERS,
        "The selected adapters cannot fit all {QWEN_LAYERS} layers at this context"
    );
    let mut counts = vec![1; capacities.len()];
    for _ in capacities.len()..QWEN_LAYERS {
        let index = counts
            .iter()
            .zip(&capacities)
            .enumerate()
            .filter(|(_, (count, maximum))| count < maximum)
            .min_by_key(|(index, (count, _))| (**count, *index))
            .map(|(index, _)| index)
            .expect("total layer capacity was validated");
        counts[index] += 1;
    }
    let mut start = 0;
    Ok(counts
        .into_iter()
        .enumerate()
        .map(|(index, count)| {
            let end = start + count;
            let stage = Stage {
                layers: start..end,
                bytes: overhead(index) + count as u64 * per_layer,
            };
            start = end;
            stage
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(index: u32, mib: u64) -> GpuBudget {
        GpuBudget {
            adapter_id: format!("00000000:{index:08x}"),
            memory_bytes: mib * MIB,
        }
    }

    #[test]
    fn balanced_split_covers_every_layer_in_order() {
        let plan = plan(768, &[gpu(1, 2048), gpu(2, 1024)]).unwrap();
        assert_eq!(plan[0].layers, 0..14);
        assert_eq!(plan[1].layers, 14..28);
    }

    #[test]
    fn balances_around_smaller_budget_and_rejects_insufficient_headroom() {
        let plan = plan(768, &[gpu(1, 2048), gpu(2, 256)]).unwrap();
        assert_eq!(plan[0].layers, 0..26);
        assert_eq!(plan[1].layers, 26..28);
        assert!(plan[1].bytes <= 256 * MIB);
        assert!(super::plan(768, &[gpu(1, 1000), gpu(2, 220)]).is_err());
        assert!(super::plan(768, &[gpu(1, 500), gpu(2, 2048)]).is_err());
    }

    #[test]
    fn rejects_duplicates_and_cpu_only_selection() {
        assert!(plan(768, &[gpu(1, 2048), gpu(1, 2048)]).is_err());
        assert!(plan(768, &[gpu(1, 2048)]).is_err());
    }
}
