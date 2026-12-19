use super::LlmTier;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TierModelSpec {
    pub model_label: &'static str,
    pub hf_repo: &'static str,
    pub filename: &'static str,
    pub size_mb: u64,
}

pub fn tier_spec(tier: LlmTier) -> TierModelSpec {
    match tier {
        LlmTier::Low2B => TierModelSpec {
            model_label: "Qwen3-1.7B-Dictation-Polish",
            hf_repo: "liangyue36/qwen3-1.7b-dictation-polish-GGUF",
            filename: "qwen3-1.7b-lora-v2_1-dpo-q6_k.gguf",
            size_mb: 1352,
        },
        LlmTier::Standard4B => TierModelSpec {
            model_label: "Qwen3.5-4B",
            hf_repo: "unsloth/Qwen3.5-4B-GGUF",
            filename: "Qwen3.5-4B-Q4_K_M.gguf",
            size_mb: 2614,
        },
        LlmTier::High9B => TierModelSpec {
            model_label: "Qwen3.5-9B",
            hf_repo: "unsloth/Qwen3.5-9B-GGUF",
            filename: "Qwen3.5-9B-Q4_K_M.gguf",
            size_mb: 5417,
        },
    }
}

pub fn llama_binary_name() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "llama-server.exe"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "llama-server"
    }
}

pub const WHISPER_TURBO_HF_REPO: &str = "ggerganov/whisper.cpp";
pub const WHISPER_TURBO_MODEL_FILENAME: &str = "ggml-large-v3-turbo-q5_0.bin";
pub const WHISPER_TURBO_MODEL_MB: f64 = 547.4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Qwen3AsrFileSpec {
    pub rel_path: &'static str,
    pub modelscope_path: &'static str,
    pub size_mb: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Qwen3AsrModelSpec {
    pub variant: &'static str,
    pub dir_name: &'static str,
    pub display_name: &'static str,
    pub modelscope_repo: &'static str,
    pub hf_repo: &'static str,
    pub total_mb: f64,
    pub max_total_len: i32,
    pub max_new_tokens: i32,
    pub files: &'static [Qwen3AsrFileSpec],
}

pub const QWEN3_ASR_06B_FILES: &[Qwen3AsrFileSpec] = &[
    Qwen3AsrFileSpec { rel_path: "conv_frontend.onnx", modelscope_path: "model_0.6B/conv_frontend.onnx", size_mb: 42.1 },
    Qwen3AsrFileSpec { rel_path: "encoder.int8.onnx", modelscope_path: "model_0.6B/encoder.int8.onnx", size_mb: 174.0 },
    Qwen3AsrFileSpec { rel_path: "decoder.int8.onnx", modelscope_path: "model_0.6B/decoder.int8.onnx", size_mb: 720.9 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/vocab.json", modelscope_path: "tokenizer/vocab.json", size_mb: 2.6 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/merges.txt", modelscope_path: "tokenizer/merges.txt", size_mb: 1.6 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/tokenizer_config.json", modelscope_path: "tokenizer/tokenizer_config.json", size_mb: 0.02 },
];

pub const QWEN3_ASR_17B_FILES: &[Qwen3AsrFileSpec] = &[
    Qwen3AsrFileSpec { rel_path: "conv_frontend.onnx", modelscope_path: "model_1.7B/conv_frontend.onnx", size_mb: 45.9 },
    Qwen3AsrFileSpec { rel_path: "encoder.int8.onnx", modelscope_path: "model_1.7B/encoder.int8.onnx", size_mb: 299.7 },
    Qwen3AsrFileSpec { rel_path: "decoder.int8.onnx", modelscope_path: "model_1.7B/decoder.int8.onnx", size_mb: 1943.1 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/vocab.json", modelscope_path: "tokenizer/vocab.json", size_mb: 2.6 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/merges.txt", modelscope_path: "tokenizer/merges.txt", size_mb: 1.6 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/tokenizer_config.json", modelscope_path: "tokenizer/tokenizer_config.json", size_mb: 0.02 },
];

pub fn qwen3_asr_spec(variant: &str) -> Option<Qwen3AsrModelSpec> {
    match variant.trim().to_ascii_lowercase().as_str() {
        "0.6b" | "06b" | "qwen3_asr_06b" => Some(Qwen3AsrModelSpec {
            variant: "0.6b",
            dir_name: "qwen3-asr-0.6b",
            display_name: "Qwen3-ASR 0.6B (INT8)",
            modelscope_repo: "zengshuishui/Qwen3-ASR-onnx",
            hf_repo: "csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25",
            total_mb: 941.2,
            max_total_len: 1024,
            max_new_tokens: 448,
            files: QWEN3_ASR_06B_FILES,
        }),
        "1.7b" | "17b" | "qwen3_asr_17b" => Some(Qwen3AsrModelSpec {
            variant: "1.7b",
            dir_name: "qwen3-asr-1.7b",
            display_name: "Qwen3-ASR 1.7B (INT8)",
            modelscope_repo: "zengshuishui/Qwen3-ASR-onnx",
            hf_repo: "thieunv-asilla/sherpa-onnx-qwen3-asr-1.7B-int8",
            total_mb: 2292.9,
            max_total_len: 1024,
            max_new_tokens: 448,
            files: QWEN3_ASR_17B_FILES,
        }),
        _ => None,
    }
}

pub const QWEN3_ASR_06B_GGUF_FILES: &[Qwen3AsrFileSpec] = &[
    Qwen3AsrFileSpec { rel_path: "Qwen3-ASR-0.6B-Q8_0.gguf", modelscope_path: "", size_mb: 767.5 },
    Qwen3AsrFileSpec { rel_path: "mmproj-Qwen3-ASR-0.6B-Q8_0.gguf", modelscope_path: "", size_mb: 204.5 },
];

pub const QWEN3_ASR_17B_GGUF_FILES: &[Qwen3AsrFileSpec] = &[
    Qwen3AsrFileSpec { rel_path: "Qwen3-ASR-1.7B-Q8_0.gguf", modelscope_path: "", size_mb: 2064.7 },
    Qwen3AsrFileSpec { rel_path: "mmproj-Qwen3-ASR-1.7B-Q8_0.gguf", modelscope_path: "", size_mb: 339.2 },
];

pub fn qwen3_asr_gguf_spec(variant: &str) -> Option<Qwen3AsrModelSpec> {
    match variant.trim().to_ascii_lowercase().as_str() {
        "0.6b" | "06b" | "qwen3_asr_06b" => Some(Qwen3AsrModelSpec {
            variant: "0.6b",
            dir_name: "qwen3-asr-0.6b-gguf",
            display_name: "Qwen3-ASR 0.6B (GGUF GPU/Metal)",
            modelscope_repo: "",
            hf_repo: "ggml-org/Qwen3-ASR-0.6B-GGUF",
            total_mb: 972.0,
            max_total_len: 2048,
            max_new_tokens: 768,
            files: QWEN3_ASR_06B_GGUF_FILES,
        }),
        "1.7b" | "17b" | "qwen3_asr_17b" => Some(Qwen3AsrModelSpec {
            variant: "1.7b",
            dir_name: "qwen3-asr-1.7b-gguf",
            display_name: "Qwen3-ASR 1.7B (GGUF GPU/Metal)",
            modelscope_repo: "",
            hf_repo: "ggml-org/Qwen3-ASR-1.7B-GGUF",
            total_mb: 2403.9,
            max_total_len: 2048,
            max_new_tokens: 768,
            files: QWEN3_ASR_17B_GGUF_FILES,
        }),
        _ => None,
    }
}

pub fn whisper_binary_name() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "whisper-server.exe"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "whisper-server"
    }
}
