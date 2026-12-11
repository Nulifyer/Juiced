//! What a GGUF tensor table says about a file's weights: bits per weight and the share of
//! bytes each ggml tensor type holds.

use serde::{Deserialize, Serialize};

/// `(name, elements per block, bytes per block)` of each ggml tensor type, from llama.cpp's
/// `gguf-py` `GGML_QUANT_SIZES` (b13046). Ids missing here were removed from ggml or are newer
/// than this table.
fn ggml_type(id: u32) -> Option<(&'static str, u64, u64)> {
    const QK_K: u64 = 256;
    Some(match id {
        0 => ("F32", 1, 4),
        1 => ("F16", 1, 2),
        2 => ("Q4_0", 32, 2 + 16),
        3 => ("Q4_1", 32, 2 + 2 + 16),
        6 => ("Q5_0", 32, 2 + 4 + 16),
        7 => ("Q5_1", 32, 2 + 2 + 4 + 16),
        8 => ("Q8_0", 32, 2 + 32),
        9 => ("Q8_1", 32, 2 + 2 + 32),
        10 => ("Q2_K", QK_K, 2 + 2 + QK_K / 16 + QK_K / 4),
        11 => ("Q3_K", QK_K, 2 + QK_K / 4 + QK_K / 8 + 12),
        12 => ("Q4_K", QK_K, 2 + 2 + QK_K / 2 + 12),
        13 => ("Q5_K", QK_K, 2 + 2 + QK_K / 2 + QK_K / 8 + 12),
        14 => ("Q6_K", QK_K, 2 + QK_K / 2 + QK_K / 4 + QK_K / 16),
        15 => ("Q8_K", QK_K, 4 + QK_K + QK_K / 8),
        16 => ("IQ2_XXS", QK_K, 2 + QK_K / 4),
        17 => ("IQ2_XS", QK_K, 2 + QK_K / 4 + QK_K / 32),
        18 => ("IQ3_XXS", QK_K, 2 + QK_K / 4 + QK_K / 8),
        19 => ("IQ1_S", QK_K, 2 + QK_K / 8 + QK_K / 16),
        20 => ("IQ4_NL", 32, 2 + 16),
        21 => ("IQ3_S", QK_K, 2 + QK_K / 4 + QK_K / 8 + QK_K / 32 + 4),
        22 => ("IQ2_S", QK_K, 2 + QK_K / 4 + QK_K / 16),
        23 => ("IQ4_XS", QK_K, 2 + 2 + QK_K / 2 + QK_K / 64),
        24 => ("I8", 1, 1),
        25 => ("I16", 1, 2),
        26 => ("I32", 1, 4),
        27 => ("I64", 1, 8),
        28 => ("F64", 1, 8),
        29 => ("IQ1_M", QK_K, QK_K / 8 + QK_K / 16 + QK_K / 32),
        30 => ("BF16", 1, 2),
        34 => ("TQ1_0", QK_K, 2 + 4 * 13),
        35 => ("TQ2_0", QK_K, 2 + 64),
        39 => ("MXFP4", 32, 1 + 16),
        40 => ("NVFP4", 64, 4 + 32),
        41 => ("Q1_0", 128, 2 + 16),
        42 => ("Q2_0", 64, 2 + 16),
        43 => ("F8_E4M3", 1, 1),
        _ => return None,
    })
}

/// Bytes one tensor of `elements` takes in type `id`, when Juiced knows the type.
pub fn tensor_bytes(id: u32, elements: u64) -> Option<u64> {
    let (_, block, bytes) = ggml_type(id)?;
    elements
        .is_multiple_of(block)
        .then(|| (elements / block).checked_mul(bytes))?
}

/// The name Juiced shows for a tensor type.
pub fn type_name(id: u32) -> String {
    ggml_type(id).map_or_else(|| format!("ggml type {id}"), |(name, _, _)| name.to_owned())
}

/// One tensor-table row, as the reader saw it.
#[derive(Clone, Debug)]
pub struct Tensor {
    pub name: String,
    pub kind: u32,
    pub elements: u64,
    pub offset: u64,
}

/// One ggml type's share of a file's model tensors.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TypeShare {
    #[serde(rename = "type")]
    pub kind: String,
    pub tensors: u64,
    pub bytes: u64,
}

/// The tensor table of one or more files of a model, summed. Model tensors leave out the
/// per-layer embedding tables (`per_layer_token_embd*`), which llama.cpp reads from disk.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct TensorStats {
    pub tensors: u64,
    /// Weights of the model tensors.
    pub parameters: u64,
    /// Bytes of the model tensors whose size is known.
    pub bytes: u64,
    /// Model tensors whose bytes could not be told: an unknown type at the end of a file
    /// whose size is unknown. Bits per weight stay unknown while any remain.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unsized_tensors: u64,
    /// Bytes of each type, largest first.
    pub types: Vec<TypeShare>,
    /// The type of `output.weight`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// The type of `token_embd.weight`, which a model without `output.weight` reuses as its head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub table_tensors: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub table_bytes: u64,
    /// ggml type ids this Juiced doesn't know; the engine may know them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unknown_types: Vec<u32>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

impl TensorStats {
    /// Sizes each tensor from its type, or from the next tensor's offset when its type is
    /// unknown: the last tensor runs to the end of the data, `data_bytes` after the table.
    pub fn from_table(tensors: &[Tensor], data_bytes: Option<u64>) -> Self {
        let mut offsets: Vec<u64> = tensors.iter().map(|tensor| tensor.offset).collect();
        offsets.sort_unstable();
        offsets.dedup();
        let span = |offset: u64| {
            let next = offsets.partition_point(|known| *known <= offset);
            match offsets.get(next) {
                Some(end) => Some(end - offset),
                None => data_bytes?.checked_sub(offset),
            }
        };
        let mut stats = Self::default();
        let mut types: Vec<TypeShare> = Vec::new();
        for tensor in tensors {
            stats.tensors += 1;
            let known = ggml_type(tensor.kind).is_some();
            if !known && !stats.unknown_types.contains(&tensor.kind) {
                stats.unknown_types.push(tensor.kind);
            }
            let bytes = tensor_bytes(tensor.kind, tensor.elements).or_else(|| span(tensor.offset));
            if tensor.name.starts_with(crate::engines::split::TABLE_TENSOR) {
                stats.table_tensors += 1;
                stats.table_bytes = stats.table_bytes.saturating_add(bytes.unwrap_or(0));
                continue;
            }
            match tensor.name.as_str() {
                "output.weight" => stats.output = Some(type_name(tensor.kind)),
                "token_embd.weight" => stats.embedding = Some(type_name(tensor.kind)),
                _ => {}
            }
            stats.parameters = stats.parameters.saturating_add(tensor.elements);
            let Some(bytes) = bytes else {
                stats.unsized_tensors += 1;
                continue;
            };
            stats.bytes = stats.bytes.saturating_add(bytes);
            let name = type_name(tensor.kind);
            match types.iter_mut().find(|share| share.kind == name) {
                Some(share) => {
                    share.tensors += 1;
                    share.bytes = share.bytes.saturating_add(bytes);
                }
                None => types.push(TypeShare {
                    kind: name,
                    tensors: 1,
                    bytes,
                }),
            }
        }
        types.sort_by(|left, right| {
            right
                .bytes
                .cmp(&left.bytes)
                .then(left.kind.cmp(&right.kind))
        });
        stats.types = types;
        stats.unknown_types.sort_unstable();
        stats
    }

    /// The tables of every file of one model, as one.
    pub fn merge(parts: &[&Self]) -> Self {
        let mut merged = Self::default();
        for part in parts {
            merged.tensors += part.tensors;
            merged.parameters = merged.parameters.saturating_add(part.parameters);
            merged.bytes = merged.bytes.saturating_add(part.bytes);
            merged.unsized_tensors += part.unsized_tensors;
            merged.table_tensors += part.table_tensors;
            merged.table_bytes = merged.table_bytes.saturating_add(part.table_bytes);
            merged.output = merged.output.take().or(part.output.clone());
            merged.embedding = merged.embedding.take().or(part.embedding.clone());
            for share in &part.types {
                match merged
                    .types
                    .iter_mut()
                    .find(|known| known.kind == share.kind)
                {
                    Some(known) => {
                        known.tensors += share.tensors;
                        known.bytes = known.bytes.saturating_add(share.bytes);
                    }
                    None => merged.types.push(share.clone()),
                }
            }
            for kind in &part.unknown_types {
                if !merged.unknown_types.contains(kind) {
                    merged.unknown_types.push(*kind);
                }
            }
        }
        merged.types.sort_by(|left, right| {
            right
                .bytes
                .cmp(&left.bytes)
                .then(left.kind.cmp(&right.kind))
        });
        merged.unknown_types.sort_unstable();
        merged
    }

    /// The type of the output head.
    pub fn head(&self) -> Option<&str> {
        self.output.as_deref().or(self.embedding.as_deref())
    }

    /// Bits per weight of the model tensors; unknown while any tensor's size is.
    pub fn bits_per_weight(&self) -> Option<f64> {
        (self.unsized_tensors == 0 && self.parameters > 0)
            .then(|| self.bytes as f64 * 8.0 / self.parameters as f64)
    }

    /// The view the API returns: rounded bits, each type's share and a one-line summary.
    pub fn view(&self) -> serde_json::Value {
        let share = |bytes: u64| {
            if self.bytes == 0 {
                0.0
            } else {
                (bytes as f64 * 1000.0 / self.bytes as f64).round() / 10.0
            }
        };
        serde_json::json!({
            "bits_per_weight": self.bits_per_weight().map(|bits| (bits * 100.0).round() / 100.0),
            "parameters": self.parameters,
            "bytes": self.bytes,
            "tensors": self.tensors,
            "types": self.types.iter().map(|known| serde_json::json!({
                "type": known.kind, "tensors": known.tensors, "bytes": known.bytes,
                "percent": share(known.bytes),
            })).collect::<Vec<_>>(),
            "output": self.head(),
            "table_tensors": self.table_tensors,
            "table_bytes": self.table_bytes,
            "unknown_types": self.unknown_types,
            "summary": self.summary(),
        })
    }

    /// "4.83 bpw, mostly Q4_K (71%), Q6_K output".
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        parts.push(match self.bits_per_weight() {
            Some(bits) => format!("{bits:.2} bpw"),
            None => "bpw unknown".to_owned(),
        });
        if let Some(main) = self.types.first().filter(|_| self.bytes > 0) {
            let percent = (main.bytes as f64 * 100.0 / self.bytes as f64).round();
            parts.push(format!("mostly {} ({percent}%)", main.kind));
        }
        if let Some(output) = self.head() {
            parts.push(format!("{output} output"));
        }
        let mut summary = parts.join(", ");
        for kind in &self.unknown_types {
            summary.push_str(&format!("; uses ggml type {kind}, unknown to Juiced"));
        }
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tensor(name: &str, kind: u32, elements: u64, offset: u64) -> Tensor {
        Tensor {
            name: name.to_owned(),
            kind,
            elements,
            offset,
        }
    }

    #[test]
    fn sizes_follow_ggml_blocks() {
        assert_eq!(tensor_bytes(12, 256), Some(144));
        assert_eq!(tensor_bytes(14, 512), Some(420));
        assert_eq!(tensor_bytes(8, 64), Some(68));
        assert_eq!(tensor_bytes(0, 10), Some(40));
        assert_eq!(tensor_bytes(12, 100), None, "partial block");
        assert_eq!(tensor_bytes(4, 32), None, "removed type");
        assert_eq!(tensor_bytes(99, 32), None, "newer than Juiced");
    }

    #[test]
    fn bits_and_shares_leave_out_per_layer_tables() {
        let stats = TensorStats::from_table(
            &[
                tensor("token_embd.weight", 12, 2560, 0),
                tensor("blk.0.ffn_down.weight", 12, 4864, 1440),
                tensor("blk.0.attn_norm.weight", 0, 256, 4176),
                tensor("output.weight", 14, 1280, 5200),
                tensor("per_layer_token_embd.weight", 20, 3200, 6250),
            ],
            Some(8050),
        );
        assert_eq!(stats.parameters, 2560 + 4864 + 256 + 1280);
        assert_eq!(stats.bytes, 1440 + 2736 + 1024 + 1050);
        assert_eq!(stats.table_tensors, 1);
        assert_eq!(stats.table_bytes, 1800);
        assert_eq!(stats.types[0].kind, "Q4_K");
        assert_eq!(stats.types[0].tensors, 2);
        assert_eq!(stats.head(), Some("Q6_K"));
        let bits = stats.bits_per_weight().unwrap();
        assert!((bits - 6250.0 * 8.0 / 8960.0).abs() < 1e-9);
        assert_eq!(
            stats.summary(),
            format!("{bits:.2} bpw, mostly Q4_K (67%), Q6_K output")
        );
    }

    #[test]
    fn an_unknown_type_is_reported_and_sized_from_offsets() {
        let table = [
            tensor("token_embd.weight", 77, 1024, 0),
            tensor("blk.0.ffn_down.weight", 12, 256, 600),
        ];
        let stats = TensorStats::from_table(&table, Some(744));
        assert_eq!(stats.unknown_types, [77]);
        assert_eq!(stats.bytes, 600 + 144);
        assert_eq!(stats.head(), Some("ggml type 77"));
        assert!(
            stats
                .summary()
                .ends_with("uses ggml type 77, unknown to Juiced")
        );
        assert!(stats.bits_per_weight().is_some());

        let last = [
            tensor("blk.0.ffn_down.weight", 12, 256, 0),
            tensor("output.weight", 77, 1024, 144),
        ];
        let stats = TensorStats::from_table(&last, None);
        assert_eq!(stats.unsized_tensors, 1);
        assert_eq!(stats.bits_per_weight(), None);
        assert!(stats.summary().starts_with("bpw unknown"));
    }

    #[test]
    fn parts_of_one_model_merge() {
        let first = TensorStats::from_table(&[tensor("token_embd.weight", 12, 512, 0)], None);
        let second = TensorStats::from_table(&[tensor("output.weight", 14, 256, 0)], None);
        let merged = TensorStats::merge(&[&first, &second]);
        assert_eq!(merged.parameters, 768);
        assert_eq!(merged.bytes, 288 + 210);
        assert_eq!(
            merged.head(),
            Some("Q6_K"),
            "a later part's output head wins"
        );
        assert_eq!(merged.types.len(), 2);
    }
}
