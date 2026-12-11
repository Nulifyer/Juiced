//! Small synthetic GGUF headers for tests: only the metadata a role or split check reads,
//! padded to a chosen length.

const STRING: u32 = 8;
const ARRAY: u32 = 9;

#[derive(Clone, Default)]
pub struct Gguf {
    tensors: u64,
    entries: Vec<(String, u32, Vec<u8>)>,
    /// `(name, ggml type, dimensions)` of each tensor, laid out back to back.
    infos: Vec<(String, u32, Vec<u64>)>,
}

fn text(value: &str) -> Vec<u8> {
    let mut bytes = (value.len() as u64).to_le_bytes().to_vec();
    bytes.extend(value.as_bytes());
    bytes
}

impl Gguf {
    pub fn new(tensors: u64) -> Self {
        Self {
            tensors,
            entries: Vec::new(),
            infos: Vec::new(),
        }
    }

    /// The keys a converted model opens with: type, architecture, basename and context.
    /// Add architecture keys, then `tokens`, then `split`, in the order llama.cpp writes them.
    pub fn model(architecture: &str, basename: Option<&str>, tensors: u64) -> Self {
        let mut header = Self::new(tensors)
            .text("general.type", "model")
            .text("general.architecture", architecture);
        if let Some(basename) = basename {
            header = header.text("general.basename", basename);
        }
        header.u32(&format!("{architecture}.context_length"), 262_144)
    }

    /// A later split part as `gguf-split` writes it: split keys only.
    pub fn part(no: u16, count: u16, tensors_total: i32, tensors: u64) -> Self {
        Self::new(tensors).split(no, count, tensors_total)
    }

    pub fn text(mut self, key: &str, value: &str) -> Self {
        self.entries.push((key.to_owned(), STRING, text(value)));
        self
    }

    pub fn bool(mut self, key: &str, value: bool) -> Self {
        self.entries
            .push((key.to_owned(), 7, vec![u8::from(value)]));
        self
    }

    pub fn u32(mut self, key: &str, value: u32) -> Self {
        self.entries
            .push((key.to_owned(), 4, value.to_le_bytes().to_vec()));
        self
    }

    pub fn split(mut self, no: u16, count: u16, tensors_total: i32) -> Self {
        self.entries
            .push(("split.no".to_owned(), 2, no.to_le_bytes().to_vec()));
        self.entries
            .push(("split.count".to_owned(), 2, count.to_le_bytes().to_vec()));
        self.entries.push((
            "split.tensors.count".to_owned(),
            5,
            tensors_total.to_le_bytes().to_vec(),
        ));
        self
    }

    /// Tensor infos with these names after the metadata; the tensor count becomes theirs.
    pub fn tensor_names(mut self, names: &[&str]) -> Self {
        self.tensors = names.len() as u64;
        self.infos = names
            .iter()
            .map(|name| ((*name).to_owned(), 8, vec![128, 1024]))
            .collect();
        self
    }

    /// Tensor infos of these types and shapes, laid out back to back with 32-byte alignment;
    /// the tensor count becomes theirs.
    pub fn typed_tensors(mut self, tensors: &[(&str, u32, &[u64])]) -> Self {
        self.tensors = tensors.len() as u64;
        self.infos = tensors
            .iter()
            .map(|(name, kind, dimensions)| ((*name).to_owned(), *kind, dimensions.to_vec()))
            .collect();
        self
    }

    /// Bytes of the tensor data after the header, when every type is known.
    pub fn data_bytes(&self) -> u64 {
        self.infos
            .iter()
            .map(|(_, kind, dimensions)| {
                crate::tensors::tensor_bytes(*kind, dimensions.iter().product())
                    .expect("known type")
                    .div_ceil(32)
                    * 32
            })
            .sum()
    }

    /// An n-gram table part as unsloth and ISTA publish it: split keys and one
    /// `per_layer_token_embd.weight` tensor.
    pub fn ngram_table(no: u16, count: u16, tensors_total: i32) -> Self {
        Self::part(no, count, tensors_total, 1).tensor_names(&["per_layer_token_embd.weight"])
    }

    /// A tokenizer vocabulary of `count` short strings, which a role read stops at.
    pub fn tokens(mut self, count: u64) -> Self {
        let mut value = STRING.to_le_bytes().to_vec();
        value.extend(count.to_le_bytes());
        for index in 0..count {
            value.extend(text(&format!("t{index}")));
        }
        self.entries
            .push(("tokenizer.ggml.tokens".to_owned(), ARRAY, value));
        self
    }

    pub fn header(&self) -> Vec<u8> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(self.tensors.to_le_bytes());
        bytes.extend((self.entries.len() as u64).to_le_bytes());
        for (key, kind, value) in &self.entries {
            bytes.extend(text(key));
            bytes.extend(kind.to_le_bytes());
            bytes.extend(value);
        }
        let mut offset = 0u64;
        for (name, kind, dimensions) in &self.infos {
            bytes.extend(text(name));
            bytes.extend((dimensions.len() as u32).to_le_bytes());
            for dimension in dimensions {
                bytes.extend(dimension.to_le_bytes());
            }
            bytes.extend(kind.to_le_bytes());
            bytes.extend(offset.to_le_bytes());
            let size =
                crate::tensors::tensor_bytes(*kind, dimensions.iter().product()).unwrap_or(1024);
            offset += size.div_ceil(32) * 32;
        }
        bytes
    }

    /// The header followed by `seed`-derived bytes up to `length`, so equal headers still
    /// make distinct files.
    pub fn file(&self, seed: u8, length: usize) -> Vec<u8> {
        let mut bytes = self.header();
        let header = bytes.len();
        bytes.extend(
            (header..length.max(header)).map(|index| (index as u8).wrapping_mul(31) ^ seed),
        );
        bytes
    }

    /// The header padded to 32 bytes, then zeroed tensor data.
    pub fn with_data(&self) -> Vec<u8> {
        let mut bytes = self.header();
        bytes.resize(bytes.len().div_ceil(32) * 32, 0);
        bytes.resize(bytes.len() + self.data_bytes() as usize, 0);
        bytes
    }

    pub fn evidence(&self, full: bool) -> crate::profiles::GgufEvidence {
        let bytes = self.header();
        crate::profiles::read_gguf_evidence(
            &mut std::io::Cursor::new(&bytes),
            bytes.len() as u64,
            full,
        )
        .expect("synthetic GGUF header")
    }
}
