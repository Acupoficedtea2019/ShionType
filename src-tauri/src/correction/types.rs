use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::domain::PunctuationStyle;
use crate::personal_memory::PersonalMemoryStore;

/// Atomic edit operation taxonomy matching Section 7 of the 16-scenario spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum EditOpKind {
    Keep,
    Delete,
    Insert,
    Replace,
    Revoke,
    Defer,
}

/// Auditable record of a single edit decision made by the correction pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedEdit {
    pub scenario_id: u8,
    pub op: EditOpKind,
    pub old_text: String,
    pub new_text: String,
    pub reason: String,
}

/// High-level application category inferred from active window / app context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppScene {
    #[default]
    General,
    CodingOrTerminal,
    ChatOrIm,
    DocumentOrMail,
}

impl AppScene {
    pub fn from_app_context(ctx: Option<&str>) -> Self {
        let Some(raw) = ctx else {
            return Self::General;
        };
        let norm = raw.trim().to_ascii_lowercase();
        if norm.is_empty() {
            return Self::General;
        }

        const CODING_TERMS: &[&str] = &[
            "vscode",
            "visual studio",
            "code",
            "cursor",
            "windsurf",
            "zed",
            "intellij",
            "pycharm",
            "webstorm",
            "clion",
            "goland",
            "rustrover",
            "rider",
            "xcode",
            "android studio",
            "neovim",
            "nvim",
            "vim",
            "emacs",
            "sublime",
            "terminal",
            "iterm",
            "warp",
            "alacritty",
            "kitty",
            "wezterm",
            "ghostty",
            "hyper",
            "powershell",
            "pwsh",
            "cmd.exe",
            "wt.exe",
            "bash",
            "zsh",
            "fish",
            "tmux",
            "ssh",
            "git",
            "ide",
            "代码",
            "终端",
            "编程",
            "命令行",
        ];
        if CODING_TERMS.iter().any(|t| norm.contains(t)) {
            return Self::CodingOrTerminal;
        }

        const DOC_TERMS: &[&str] = &[
            "word",
            "winword",
            "wps",
            "docs",
            "google docs",
            "notion",
            "obsidian",
            "typora",
            "logseq",
            "yuque",
            "语雀",
            "bear",
            "pages",
            "libreoffice",
            "writer",
            "outlook",
            "thunderbird",
            "foxmail",
            "gmail",
            "apple mail",
            "mail",
            "email",
            "latex",
            "overleaf",
            "document",
            "markdown",
            "文档",
            "邮件",
            "邮箱",
            "报告",
            "论文",
            "周报",
            "纪要",
            "开发文档",
        ];
        if DOC_TERMS.iter().any(|t| norm.contains(t)) {
            return Self::DocumentOrMail;
        }

        const CHAT_TERMS: &[&str] = &[
            "wechat",
            "weixin",
            "微信",
            "wecom",
            "企业微信",
            "feishu",
            "lark",
            "飞书",
            "dingtalk",
            "钉钉",
            "slack",
            "discord",
            "telegram",
            "teams",
            "whatsapp",
            "signal",
            "imessage",
            "messages",
            "line",
            "qq",
            "messenger",
            "chat",
            "im",
            "聊天",
            "消息",
            "沟通",
        ];
        if CHAT_TERMS.iter().any(|t| norm.contains(t)) {
            return Self::ChatOrIm;
        }

        Self::General
    }
}

/// Byte-range and utterance-level locks computed before any rewriting stage runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProtectionMask {
    pub locked_byte_ranges: Vec<Range<usize>>,
    pub is_meta_preserve_utterance: bool,
    pub is_imperative_edit_command: bool,
}

impl ProtectionMask {
    pub fn overlaps(&self, range: &Range<usize>) -> bool {
        self.locked_byte_ranges.iter().any(|locked| {
            if range.start == range.end {
                locked.start < range.start && range.start < locked.end
            } else {
                locked.start < range.end && range.start < locked.end
            }
        })
    }

    pub fn is_fully_protected_utterance(&self) -> bool {
        self.is_meta_preserve_utterance || self.is_imperative_edit_command
    }
}

/// Stateless input snapshot passed to the deterministic correction pipeline.
pub struct CorrectionInput<'a> {
    pub raw: &'a str,
    pub is_final: bool,
    pub app_context: Option<&'a str>,
    pub user_hotwords: &'a [String],
    pub memory: Option<&'a PersonalMemoryStore>,
    pub enable_itn: bool,
    pub enable_thousands_sep: bool,
    pub enable_24h_time: bool,
    pub enable_spoken_punct: bool,
    pub enable_structured_list: bool,
    pub punctuation_style: PunctuationStyle,
    pub allow_chained_repairs: bool,
    pub allow_decimal_repairs: bool,
}

impl<'a> CorrectionInput<'a> {
    /// Profile aligned with ShionType-RepairLab (self-repair only, no ITN/punct/list rewrites).
    pub fn for_repair_lab(raw: &'a str, is_final: bool, strict_round1: bool) -> Self {
        Self {
            raw,
            is_final,
            app_context: None,
            user_hotwords: &[],
            memory: None,
            enable_itn: false,
            enable_thousands_sep: false,
            enable_24h_time: false,
            enable_spoken_punct: false,
            enable_structured_list: false,
            punctuation_style: PunctuationStyle::Smart,
            allow_chained_repairs: !strict_round1,
            allow_decimal_repairs: !strict_round1,
        }
    }

    /// Full 16-scenario daily dictation profile with normalization and chained/decimal repairs enabled.
    pub fn for_dictation(
        raw: &'a str,
        is_final: bool,
        app_context: Option<&'a str>,
        user_hotwords: &'a [String],
        memory: Option<&'a PersonalMemoryStore>,
    ) -> Self {
        Self {
            raw,
            is_final,
            app_context,
            user_hotwords,
            memory,
            enable_itn: true,
            enable_thousands_sep: true,
            enable_24h_time: true,
            enable_spoken_punct: true,
            enable_structured_list: true,
            punctuation_style: PunctuationStyle::Smart,
            allow_chained_repairs: true,
            allow_decimal_repairs: true,
        }
    }
}

/// Result returned by the correction engine for a single ASR snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorrectionOutcome {
    pub text: String,
    pub edits: Vec<AppliedEdit>,
    pub deferred: bool,
    pub needs_llm_escalation: bool,
    pub fact_guard_revoked: bool,
    pub elapsed_us: u64,
}

impl CorrectionOutcome {
    pub fn keep(raw: &str, elapsed_us: u64) -> Self {
        Self {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            fact_guard_revoked: false,
            elapsed_us,
        }
    }
}
