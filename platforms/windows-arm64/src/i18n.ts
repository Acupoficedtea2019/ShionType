import type {
  HotkeyBinding,
  LlmTier,
  PolishTemplate,
  ResolvedLanguage,
  SetupStepProgress,
  UiLanguage,
} from "./types";

export function detectBrowserLanguage(): ResolvedLanguage {
  if (typeof navigator === "undefined") return "en";
  const langs =
    Array.isArray(navigator.languages) && navigator.languages.length > 0
      ? navigator.languages
      : [navigator.language || "en"];
  for (const l of langs) {
    if (typeof l === "string" && l.trim().toLowerCase().startsWith("zh")) {
      return "zh";
    }
  }
  return "en";
}

export function resolveUiLanguage(
  pref: UiLanguage | string | undefined | null,
  systemLang: ResolvedLanguage,
): ResolvedLanguage {
  const normalized = (pref ?? "auto").toString().trim().toLowerCase();
  if (normalized === "zh" || normalized.startsWith("zh-") || normalized.startsWith("zh_")) {
    return "zh";
  }
  if (normalized === "en" || normalized.startsWith("en-") || normalized.startsWith("en_")) {
    return "en";
  }
  return systemLang;
}

export function formatModifierLabelLocalized(
  mod: string,
  lang: ResolvedLanguage,
  isMac: boolean,
): string {
  if (isMac) {
    const macMap: Record<string, string> = {
      Alt: "⌥",
      Ctrl: "⌃",
      Shift: "⇧",
      Win: "⌘",
    };
    return macMap[mod] ?? mod;
  }
  if (lang === "en" && mod === "Win") {
    return "Win";
  }
  return mod;
}

export function formatKeyLabelLocalized(
  key: string,
  lang: ResolvedLanguage,
  isMac: boolean,
): string {
  if (isMac) {
    const macMap: Record<string, string> = {
      RightAlt: lang === "zh" ? "右Option ⌥" : "Right Option ⌥",
      LeftAlt: lang === "zh" ? "左Option ⌥" : "Left Option ⌥",
      RightCtrl: lang === "zh" ? "右Control ⌃" : "Right Control ⌃",
      LeftCtrl: lang === "zh" ? "左Control ⌃" : "Left Control ⌃",
      RightShift: lang === "zh" ? "右Shift ⇧" : "Right Shift ⇧",
      LeftShift: lang === "zh" ? "左Shift ⇧" : "Left Shift ⇧",
      LeftWin: lang === "zh" ? "左Command ⌘" : "Left Command ⌘",
      RightWin: lang === "zh" ? "右Command ⌘" : "Right Command ⌘",
      CapsLock: "CapsLock",
      Space: "Space",
      Backquote: "`",
      Minus: "-",
      Equal: "=",
    };
    if (macMap[key]) return macMap[key];
  } else {
    const winMap: Record<string, string> = {
      RightAlt: lang === "zh" ? "右Alt" : "Right Alt",
      LeftAlt: lang === "zh" ? "左Alt" : "Left Alt",
      RightCtrl: lang === "zh" ? "右Ctrl" : "Right Ctrl",
      LeftCtrl: lang === "zh" ? "左Ctrl" : "Left Ctrl",
      RightShift: lang === "zh" ? "右Shift" : "Right Shift",
      LeftShift: lang === "zh" ? "左Shift" : "Left Shift",
      LeftWin: lang === "zh" ? "左Win" : "Left Win",
      RightWin: lang === "zh" ? "右Win" : "Right Win",
      CapsLock: "CapsLock",
      Space: "Space",
      Backquote: "`",
      Minus: "-",
      Equal: "=",
    };
    if (winMap[key]) return winMap[key];
  }

  if (key.startsWith("Key") && key.length === 4) return key.slice(3);
  if (key.startsWith("Digit") && key.length === 6) return key.slice(5);
  return key;
}

export function formatHotkeyLocalized(
  binding: HotkeyBinding | null | undefined,
  lang: ResolvedLanguage,
  isMac: boolean,
): string {
  if (!binding || !binding.key) {
    return lang === "zh" ? "未设置" : "Not set";
  }
  const parts = [
    ...binding.modifiers.map((m) => formatModifierLabelLocalized(m, lang, isMac)),
    formatKeyLabelLocalized(binding.key, lang, isMac),
  ];
  return parts.join(" ");
}

export interface TierCopy {
  tier: LlmTier;
  level: string;
  modelName: string;
  quant: string;
  sizeLabel: string;
  sizeMb: number;
  summary: string;
}

const ZH_MESSAGES = {
  langName: "简体中文",
  languageOptions: {
    auto: "跟随系统",
    zh: "简体中文",
    en: "English",
  },
  overlay: {
    titlePolishing: "SenseVoice + Qwen3.5 本地精转整理中...",
    titleSpeaking: "正在语音输入",
    titleIdle: "按住说话...",
    polishingPlaceholder: "正在高精度整理...",
    continuousPlaceholder: "连续听写中 · Enter 结束",
    tagPolishing: "整理中",
    tagContinuous: "连续模式",
    tagDraft: "实时草稿",
  },
  setup: {
    headerTitle: "ShionType · 初始化安装向导",
    returnMain: "返回主界面",
    minimize: "最小化",
    hideToTray: "隐藏到托盘",
    pageSelectTitle: "选择模型规格并配置运行环境",
    unsupportedArch: (os: string, arch: string) =>
      `当前检测到 ${os} / ${arch} 架构，暂不支持在此架构直接编译运行。`,
    macPermTitle: "macOS 隐私权限授权提示",
    macPermDesc: "全局热键与跨应用上屏需要放行「辅助功能」「输入监控」与「麦克风」权限",
    macAccessibility: "辅助功能",
    macInputMonitoring: "输入监控",
    macMic: "麦克风",
    hwDetected: (gpu: string, ramGb: number) => `硬件检测：${gpu} · ${ramGb} GB 内存`,
    hwIntegratedGpu: "集成显卡",
    hwDescMac: "检测到 Apple Silicon / macOS 环境，已默认匹配 Metal 统一内存 GPU 加速",
    hwDescSnapdragonNpu:
      "检测到骁龙 X 系列 ARM64 处理器（Hexagon NPU），已默认匹配高通 GenieX + Qwen3-4B (QNN W4A16)",
    hwDescWinArm64: "检测到 Windows ARM64（骁龙 X Elite / Oryon）环境，已默认匹配原生 ARM64 引擎",
    hwDescNvidia: "检测到 NVIDIA 显卡，已默认匹配 CUDA 12.4 加速与标准 4B 模型",
    hwDescFallback: "未检测到 NVIDIA 显卡，已自动适配 Vulkan / CPU 通用推理引擎（无需 CUDA）",
    reuseExistingBtn: "一键复用已有本地模型",
    recommendedBadge: "推荐本机",
    modelSizePrefix: "模型大小：",
    tiers: [
      {
        tier: "2b",
        level: "低配档",
        modelName: "Qwen3.5-2B",
        quant: "Q4_K_M",
        sizeLabel: "1.19 GB（1222 MB）",
        sizeMb: 1222,
        summary: "适合轻薄本、核显或 8–16 GB 内存，亚秒级响应",
      },
      {
        tier: "4b",
        level: "标准配置",
        modelName: "Qwen3.5-4B",
        quant: "Q4_K_M",
        sizeLabel: "2.55 GB（2614 MB）",
        sizeMb: 2614,
        summary: "速度与纠错精度兼顾，主流独显 / 16–32 GB 内存首选",
      },
      {
        tier: "9b",
        level: "高配档",
        modelName: "Qwen3.5-9B",
        quant: "Q4_K_M",
        sizeLabel: "5.29 GB（5417 MB）",
        sizeMb: 5417,
        summary: "适合 12 GB+ 显存或高配主机，复杂专词与长文润色最强",
      },
    ] as TierCopy[],
    qnnModelCard: {
      level: "骁龙 NPU",
      modelName: "Qwen3-4B-Instruct-2507",
      quant: "QNN W4A16",
      sizeLabel: "2.49 GB（2545 MB）",
      sizeMb: 2545,
      summary: "专为骁龙 X 系列 45 TOPS Hexagon NPU 预编译，低功耗、低延迟直接改写，推荐首选",
    },
    qnnSmartScreenHint:
      "提示：选择骁龙 NPU 模式时会自动下载高通官方 GenieX 运行时（约 71 MB），首次安装若遇 Windows SmartScreen 拦截请点“更多信息 → 仍要运行”。如需 Qwen3.5 (GGUF)，可在下方切换至 Oryon CPU 或 Adreno OpenCL。",
    backendTitle: "推理加速引擎（llama.cpp）",
    backendDescMac: "Apple Silicon 推荐开启 Metal 统一内存 GPU 加速",
    backendDescSnapdragonNpu:
      "骁龙 X 默认推荐 Qualcomm Hexagon NPU（GenieX / QNN），亦可切回 Oryon CPU 或 Adreno OpenCL 使用 Qwen3.5",
    backendDescWinArm64: "骁龙 X Elite 默认推荐 Oryon ARM64 CPU，亦可选配 Adreno OpenCL 或 Vulkan 实验加速",
    backendDescWin: "N 卡选 CUDA 12.4；AMD/Intel 显卡或核显可选 Vulkan / CPU",
    backendOptions: {
      metal: "Apple Metal GPU 加速（约 36 MB）",
      cuda: "NVIDIA CUDA 12.4（约 734 MB）",
      vulkan: "Vulkan 通用 GPU（约 37 MB）",
      cpuMac: "纯 CPU 通用模式（约 36 MB）",
      cpuWin: "纯 CPU 通用模式（约 25 MB）",
      qnnNpu: "Qualcomm Hexagon NPU（GenieX / QNN · 约 71 MB）",
      cpuArm64: "Oryon ARM64 CPU（Qwen3.5 GGUF · 约 13 MB）",
      openclAdreno: "Adreno OpenCL GPU（Qwen3.5 GGUF · 约 14 MB）",
      vulkanArm64: "Vulkan ARM64 GPU（约 25 MB）",
    },
    mirrorTitle: "下载线路",
    mirrorDesc:
      "无法访问 GitHub 时默认走国内加速镜像，也可指定 Gitee Release 地址或导入离线目录",
    mirrorOptions: {
      cn_mirror: "国内加速源（hf-mirror + 镜像代理）",
      github_official: "GitHub / HuggingFace 官方直连",
      custom: "自定义 Gitee / 镜像地址前缀",
      local_offline: "导入本地离线模型目录（零下载）",
    },
    customMirrorTitle: "自定义源地址前缀（如 Gitee Release 下载目录）",
    customMirrorPlaceholder:
      "例如：https://gitee.com/your-name/shion-type-models/releases/download/v0.5",
    modelsDirTitle: "模型存放目录（默认自动选择剩余容量最大磁盘）",
    driveFree: (name: string, freeGb: number) => `${name} 剩余 ${freeGb} GB`,
    offlineModeHint: "离线校验模式：将直接验证所选目录中的模型与引擎文件",
    downloadSizeHint: (gb: string) =>
      `预计下载总大小：约 ${gb} GB（支持断点续传与逐项校验）`,
    startBtn: "开始安装并适配",
    errEmptyDir: "请先填写模型存放目录",
    progressTitleDone: "全部组件已适配就绪",
    progressTitleFailed: "安装未完成",
    progressTitleRunning: "正在安装并适配本地运行环境",
    overallProgress: (pct: string) => `总进度：${pct}%`,
    targetDirLabel: (dir: string) => `目标目录：${dir}`,
    cancelBtn: "取消安装",
    backToConfigBtn: "返回更换源或配置",
    retryBtn: "断点续传重试",
    enterAppBtn: "立即进入 ShionType",
    initialSteps: [
      { id: "env", title: "环境与目录初始化", status: "pending", detail: "准备中", percent: 0, downloaded_mb: 0, total_mb: 0, speed_mb_s: 0 },
      { id: "llama", title: "llama.cpp 推理引擎", status: "pending", detail: "等待开始", percent: 0, downloaded_mb: 0, total_mb: 0, speed_mb_s: 0 },
      { id: "asr", title: "语音识别双引擎", status: "pending", detail: "等待开始", percent: 0, downloaded_mb: 0, total_mb: 0, speed_mb_s: 0 },
      { id: "llm", title: "Qwen3.5 大语言模型", status: "pending", detail: "等待开始", percent: 0, downloaded_mb: 0, total_mb: 0, speed_mb_s: 0 },
      { id: "verify", title: "全链路适配自检", status: "pending", detail: "等待开始", percent: 0, downloaded_mb: 0, total_mb: 0, speed_mb_s: 0 },
    ] as SetupStepProgress[],
  },
  workbench: {
    nav: {
      voice: "语音输入",
      longform: "长文与纪要",
      snippets: "词库与常用语",
      appearance: "外观",
      logs: "输入记录",
      engine: "本地引擎",
    },
    winMinimize: "最小化",
    winHideToTray: "隐藏到系统托盘",
    winHideTooltip: "隐藏到托盘（后台继续响应热键）",
    keyPillTooltip: "点击录入快捷键（支持单键如左Ctrl/右Alt，或组合键，Esc取消）",
    keyPillRecording: "请按下按键...",
    keyPillClearAria: "清除快捷键",
    templates: [
      { value: "quick_clean", label: "极速顺句" },
      { value: "detailed_proofread", label: "精细校对" },
      { value: "meeting_minutes", label: "结构化纪要" },
      { value: "formal_report", label: "邮件/汇报" },
    ] as Array<{ value: PolishTemplate; label: string }>,
    toasts: {
      saveFailed: (err: string) => `保存失败: ${err}`,
      hotkeyUpdated: (hk: string) => `热键已更新为：${hk}`,
      hotkeyCancelled: "已取消热键录制",
      hotkeyCleared: "已清除快捷键",
      captureEnded: (sec: string) => `录音结束 (${sec}s)`,
      longformStarted: "已开始长文录音",
      captureFailed: (err: string) => `录音失败: ${err}`,
      needInputBeforePolish: "请先录音或输入待整理内容",
      polishDone: (ms: number) => `整理完成 (${ms} ms)`,
      polishFailed: (err: string) => `整理失败: ${err}`,
      pastedToCursor: "已输出到当前光标窗口",
      pasteFailed: (err: string) => `输出失败: ${err}`,
      hotwordAdded: (w: string) => `已添加热词：${w}`,
      needSnippetFields: "请填写触发口令和替换内容",
      snippetAdded: (t: string) => `已添加常用语口令：${t}`,
      importEmpty: "未识别到可导入的热词或常用语条目",
      importDone: (summary: string) => `导入完成：${summary}`,
      importAddedHotwords: (n: number) => `新增热词 ${n} 条`,
      importSkippedHotwords: (n: number) => `重复热词 ${n} 条`,
      importAddedSnippets: (n: number) => `新增常用语 ${n} 条`,
      importUpdatedSnippets: (n: number) => `更新常用语 ${n} 条`,
      importFailed: (err: string) => `导入失败: ${err}`,
      exportedMd: "已导出 Markdown 词库文件",
      exportFailed: (err: string) => `导出失败: ${err}`,
      asrLangSwitched: "已切换识别语言偏好",
      globalHotkeysOn: "已开启全局快捷键",
      globalHotkeysOff: "已暂停全局快捷键",
      micSelected: (m: string) => `麦克风：${m}`,
      micAutoReset: "已切回自动检测麦克风",
      punctUpdated: "已更新标点设置",
      copiedClipboard: "已复制到剪贴板",
      smartCalcOn: "已开启智能算式补全",
      smartCalcOff: "已关闭智能算式补全",
      weatherOn: "已开启后台天气缓存",
      weatherOff: "已关闭天气联网，恢复纯离线运行",
      weatherCityUpdated: "已更新天气城市",
      weatherUpdated: (p: string) => `天气已更新：${p}`,
      weatherRefreshed: "天气已刷新",
      weatherRefreshFailed: (err: string) => `刷新失败: ${err}`,
      outputModeUpdated: "已更新上屏显示方式",
      uiLangUpdated: "已更新界面语言",
      copiedLog: "已复制今日日志",
      llmStarting: "正在拉起本地大模型服务...",
      llmStartFailed: (err: string) => `启动失败: ${err}`,
      asrReloaded: "语音识别引擎已重载",
      contextCleared: "已清空语境记忆",
      advancedSaved: "高级配置已保存",
    },
    voice: {
      title: "语音输入",
      macPermTitle: "需要授予 macOS 辅助功能与输入监控权限",
      macPermDesc: "授权后全局热键和跨应用自动上屏才可正常生效",
      macPermGrant: "授权辅助功能",
      macPermRecheck: "重新检测",
      intro1: "语音实时转写到输入框，本地离线又快又准",
      intro2: "连续输入不限时长，超长内容自动分段",
      intro3: "支持中文、英文及多种方言自由混说",
      asrAuto: "自由混说",
      asrZh: "中文普通话优先",
      asrYue: "粤语优先",
      asrEn: "英文优先",
      hotkeysGroup: "快捷键",
      toggleAria: "启用启动语音输入快捷键",
      toggleTitle: "启动语音输入",
      toggleDesc: "按下可开启连续语音输入，再次按快捷键或 Enter 结束",
      holdAria: "启用按住说话快捷键",
      holdTitle: "按住说话",
      holdDesc: "按住可语音输入，松手结束",
      globalTitle: "快捷键全局生效",
      globalDesc: "在其他应用输入框中，可通过快捷键直接唤醒语音输入",
      micTitle: "麦克风",
      micDesc: "设置语音输入的默认麦克风",
      micAuto: "自动检测",
      micSystemDefaultSuffix: "（系统默认）",
      punctTitle: "标点设置",
      punctDesc: "设置语音转写后的标点与本地模型整理风格",
      punctSmart: "智能标点",
      punctCasual: "轻量口语（去句末句号）",
      punctCleanOnly: "仅去口水词",
      punctRaw: "无标点（极速直出）",
    },
    longform: {
      title: "长文与纪要",
      stopRec: "停止录音",
      startRec: "开始长录音",
      polishingBtn: "整理中...",
      polishBtn: "AI 整理",
      rawLabel: "实时转写原文",
      rawPlaceholder: "点击开始长录音，或粘贴会议口述转写文本...",
      outputLabel: "整理输出",
      outputPlaceholder: "整理后的文本将显示在这里...",
      copyBtn: "复制结果",
      pasteBtn: "粘贴到光标处",
      clearBtn: "清空",
      segmentsTitle: (n: number) => `分段记录（${n} 段）`,
    },
    snippets: {
      title: "词库与常用语",
      importBtn: "导入 MD / TXT",
      exportBtn: "导出 MD",
      snippetsTitle: "常用语口令",
      importSnippetsBtn: "导入口令",
      snippetsDesc: "说出触发口令时，自动替换为预设的常用文本（如邮箱、签名、地址）",
      triggerPlaceholder: "触发口令，如：我的邮箱",
      contentPlaceholder: "展开内容，如：name@company.com",
      addBtn: "添加",
      enableAria: (t: string) => `启用 ${t}`,
      deleteBtn: "删除",
      hotwordsTitle: "专有热词",
      importHotwordsBtn: "导入热词",
      hotwordsDesc: "提升人名、项目名、英文术语的同音纠偏准确率",
      hotwordPlaceholder: "输入专有名词，如 ShionType、SenseVoice",
      extGroupTitle: "智能扩展",
      smartCalcTitle: "智能算式补全",
      smartCalcDesc: "说出「10加21等于」或输入「10+21=」时，本地精确算出并补全结果",
      weatherTitle: "天气变量缓存（联网可选）",
      weatherFetching: "已开启 · 正在后台静默获取...",
      weatherOffDesc: "关闭时不联网；开启后后台每 30 分钟缓存天气供 {{weather}} 使用",
      weatherCityTitle: "默认城市",
      weatherCityDesc: "推荐填写固定城市（如：上海），留空则按网络 IP 尝试定位",
      weatherCityPlaceholder: "自动定位",
      weatherRefreshing: "刷新中...",
      weatherRefreshBtn: "刷新",
      guideSummary: "查看 MD / TXT 导入格式与动态变量示例",
      guideSample: `## 专有热词
- ShionType
- SenseVoice、Qwen3.5-4B

## 常用语口令（支持动态变量 {{date}} / {{date_cn}} / {{time}} / {{weekday}} / {{tomorrow_cn}} / {{weather}}）
| 触发口令 | 展开内容 | 状态 |
| --- | --- | --- |
| 日报开头 | 【日报 {{date}} {{weekday}}】\\n今日完成： | 启用 |
| 今天日期 | {{date_cn}}（{{weekday}}） | 启用 |
| 我的邮箱 | name@company.com | 启用 |
- 会议链接 -> https://meet.example.com/101

内置快捷指令：说出「今天是几号」「昨天是几号」「明天几号」「前天/后天几号」「今天星期几」「现在几点」「插入天气（需开启天气）」直接展开。`,
    },
    appearance: {
      title: "外观",
      orbTitle: "清透淡蓝悬浮球",
      orbDesc: "支持在屏幕任意位置拖拽悬浮，说话时声纹实时律动",
      orbToggleBtn: "显示 / 隐藏悬浮球",
      uiLangTitle: "界面语言",
      uiLangDesc: "默认自动检测操作系统语言（支持简体中文 / English）",
      deliveryTitle: "实时草稿与上屏方式",
      deliveryDesc: "推荐悬浮球右侧气泡实时显示草稿，结束后一次性高质量上屏",
      deliveryPill: "悬浮实时草稿气泡（推荐）",
      deliveryInline: "输入框内退格覆盖（实验）",
      typingTitle: "逐字模拟输出",
      typingDesc: "优先模拟键击输出，多行内容自动切换剪贴板无痕粘贴",
      delayTitle: "剪贴板恢复延迟 (ms)",
      delayDesc: "仅在启用粘贴回退时生效，保护原有剪贴板内容",
    },
    logs: {
      title: "输入记录",
      defaultPathHint: "按天记录在项目 logs 目录",
      refreshBtn: "刷新",
      copyAllBtn: "复制全文",
      emptyValue: "今天还没有语音转换记录，按下快捷键说一句话试试吧。",
    },
    engine: {
      title: "本地引擎",
      llmTitle: (model: string) => `本地整理大模型（${model}）`,
      llmOnline: "运行中 · 本地推理服务在线",
      llmLoading: "正在加载模型权重...",
      llmOffline: "未连接 · 点击右侧启动本地推理服务",
      startBtn: "启动",
      stopBtn: "停止",
      checkBtn: "检测",
      asrTitle: "本地语音识别（ASR）",
      asrUnchecked: "未检测",
      reloadBtn: "重载",
      wizardRowTitle: (model: string, backend: string) =>
        `模型规格与安装向导（${model} · ${backend}）`,
      wizardRowDesc: "可在 2B（低配）/ 4B（标准）/ 9B（高配）Q4_K_M 及加速后端之间随时切换",
      wizardBtn: "切换模型 / 安装向导",
      autoStartTitle: "随软件启动本地大模型",
      autoStartDesc: "后台无窗口拉起 llama-server 并启用上下文缓存",
      contextTitle: "跨句上下文记忆",
      contextActive: (preview: string) => `当前语境：${preview}`,
      contextEmpty: "暂无近期语境缓存（有效期 3 分钟）",
      clearBtn: "清空",
      advancedSummary: "高级路径与诊断工作台热键配置",
      reviewHotkeyLabel: "长文工作台唤起热键",
      llamaBinLabel: "llama-server 路径",
      ggufPathLabel: "GGUF 模型路径",
      asrDirLabel: "ASR 模型目录",
      serverUrlLabel: "本地服务地址",
      savePathsBtn: "保存路径配置",
    },
  },
};

const EN_MESSAGES: typeof ZH_MESSAGES = {
  langName: "English",
  languageOptions: {
    auto: "Auto (System)",
    zh: "简体中文",
    en: "English",
  },
  overlay: {
    titlePolishing: "Polishing with SenseVoice + Qwen3.5...",
    titleSpeaking: "Listening to voice input",
    titleIdle: "Hold to speak...",
    polishingPlaceholder: "Refining locally...",
    continuousPlaceholder: "Continuous dictation · Enter to finish",
    tagPolishing: "Polishing",
    tagContinuous: "Continuous",
    tagDraft: "Live Draft",
  },
  setup: {
    headerTitle: "ShionType · Setup Wizard",
    returnMain: "Back to Settings",
    minimize: "Minimize",
    hideToTray: "Hide to tray",
    pageSelectTitle: "Choose Model Tier & Runtime Environment",
    unsupportedArch: (os: string, arch: string) =>
      `Detected ${os} / ${arch}, which is not supported for direct execution on this build.`,
    macPermTitle: "macOS Privacy Permissions",
    macPermDesc:
      "Grant Accessibility, Input Monitoring, and Microphone permissions for global hotkeys and cross-app text insertion",
    macAccessibility: "Accessibility",
    macInputMonitoring: "Input Monitoring",
    macMic: "Microphone",
    hwDetected: (gpu: string, ramGb: number) => `Hardware: ${gpu} · ${ramGb} GB RAM`,
    hwIntegratedGpu: "Integrated GPU",
    hwDescMac: "Apple Silicon / macOS detected — Metal unified-memory GPU acceleration selected by default",
    hwDescSnapdragonNpu:
      "Snapdragon X ARM64 SoC (Hexagon NPU) detected — Qualcomm GenieX + Qwen3-4B (QNN W4A16) selected by default",
    hwDescWinArm64: "Windows ARM64 (Snapdragon X / Oryon) detected — Native ARM64 runtime selected by default",
    hwDescNvidia: "NVIDIA GPU detected — CUDA 12.4 acceleration and Standard 4B model matched by default",
    hwDescFallback:
      "No NVIDIA GPU detected — Vulkan / CPU runtime matched automatically (no CUDA required)",
    reuseExistingBtn: "Reuse Existing Local Models",
    recommendedBadge: "Recommended",
    modelSizePrefix: "Size: ",
    tiers: [
      {
        tier: "2b",
        level: "Light",
        modelName: "Qwen3.5-2B",
        quant: "Q4_K_M",
        sizeLabel: "1.19 GB (1222 MB)",
        sizeMb: 1222,
        summary: "Best for thin laptops, iGPUs, or 8–16 GB RAM with sub-second latency",
      },
      {
        tier: "4b",
        level: "Standard",
        modelName: "Qwen3.5-4B",
        quant: "Q4_K_M",
        sizeLabel: "2.55 GB (2614 MB)",
        sizeMb: 2614,
        summary: "Balanced speed & accuracy; ideal for mainstream GPUs or 16–32 GB RAM",
      },
      {
        tier: "9b",
        level: "High",
        modelName: "Qwen3.5-9B",
        quant: "Q4_K_M",
        sizeLabel: "5.29 GB (5417 MB)",
        sizeMb: 5417,
        summary: "For 12 GB+ VRAM or high-spec hosts; best domain terms & long-form polish",
      },
    ],
    qnnModelCard: {
      level: "Snapdragon NPU",
      modelName: "Qwen3-4B-Instruct-2507",
      quant: "QNN W4A16",
      sizeLabel: "2.49 GB (2545 MB)",
      sizeMb: 2545,
      summary: "Pre-compiled for Snapdragon X 45 TOPS Hexagon NPU — low-power, non-thinking direct polish",
    },
    qnnSmartScreenHint:
      "Note: NPU mode installs Qualcomm GenieX (~71 MB). If Windows SmartScreen prompts on first install, click 'More info → Run anyway'. Switch to Oryon CPU or Adreno OpenCL below to use Qwen3.5 GGUF.",
    backendTitle: "Inference Backend (llama.cpp)",
    backendDescMac: "Apple Silicon recommends Metal unified-memory GPU acceleration",
    backendDescSnapdragonNpu:
      "Snapdragon X defaults to Qualcomm Hexagon NPU (GenieX / QNN); switch to Oryon CPU or Adreno OpenCL for Qwen3.5 GGUF",
    backendDescWinArm64: "Snapdragon X defaults to Oryon ARM64 CPU; Adreno OpenCL & Vulkan are also available",
    backendDescWin: "Use CUDA 12.4 for NVIDIA GPUs; Vulkan / CPU for AMD, Intel, or integrated graphics",
    backendOptions: {
      metal: "Apple Metal GPU (~36 MB)",
      cuda: "NVIDIA CUDA 12.4 (~734 MB)",
      vulkan: "Vulkan Universal GPU (~37 MB)",
      cpuMac: "CPU Only (~36 MB)",
      cpuWin: "CPU Only (~25 MB)",
      qnnNpu: "Qualcomm Hexagon NPU (GenieX / QNN · ~71 MB)",
      cpuArm64: "Oryon ARM64 CPU (Qwen3.5 GGUF · ~13 MB)",
      openclAdreno: "Adreno OpenCL GPU (Qwen3.5 GGUF · ~14 MB)",
      vulkanArm64: "Vulkan ARM64 GPU (~25 MB)",
    },
    mirrorTitle: "Download Source",
    mirrorDesc:
      "Switch between official GitHub/HuggingFace, China mirror (hf-mirror), custom Gitee URL, or offline directory",
    mirrorOptions: {
      cn_mirror: "China Mirror (hf-mirror + Proxy)",
      github_official: "GitHub / HuggingFace Official",
      custom: "Custom Gitee / Mirror URL Prefix",
      local_offline: "Import Local Offline Directory (No Download)",
    },
    customMirrorTitle: "Custom Base URL (e.g., Gitee Release directory)",
    customMirrorPlaceholder:
      "Example: https://gitee.com/your-name/shion-type-models/releases/download/v0.5",
    modelsDirTitle: "Models Directory (Defaults to drive with most free space)",
    driveFree: (name: string, freeGb: number) => `${name} (${freeGb} GB free)`,
    offlineModeHint: "Offline check mode: verifies existing models and binaries in the selected folder",
    downloadSizeHint: (gb: string) =>
      `Estimated total download: ~${gb} GB (resumable with checksum verification)`,
    startBtn: "Install & Configure",
    errEmptyDir: "Please specify a models directory first",
    progressTitleDone: "All Components Ready",
    progressTitleFailed: "Installation Incomplete",
    progressTitleRunning: "Installing & Configuring Local Runtime",
    overallProgress: (pct: string) => `Overall: ${pct}%`,
    targetDirLabel: (dir: string) => `Directory: ${dir}`,
    cancelBtn: "Cancel Install",
    backToConfigBtn: "Back to Settings",
    retryBtn: "Resume & Retry",
    enterAppBtn: "Launch ShionType",
    initialSteps: [
      { id: "env", title: "Environment & Directory Setup", status: "pending", detail: "Preparing", percent: 0, downloaded_mb: 0, total_mb: 0, speed_mb_s: 0 },
      { id: "llama", title: "llama.cpp Runtime Engine", status: "pending", detail: "Waiting", percent: 0, downloaded_mb: 0, total_mb: 0, speed_mb_s: 0 },
      { id: "asr", title: "Dual Speech Recognition Engines", status: "pending", detail: "Waiting", percent: 0, downloaded_mb: 0, total_mb: 0, speed_mb_s: 0 },
      { id: "llm", title: "Qwen3.5 Language Model", status: "pending", detail: "Waiting", percent: 0, downloaded_mb: 0, total_mb: 0, speed_mb_s: 0 },
      { id: "verify", title: "End-to-End Verification", status: "pending", detail: "Waiting", percent: 0, downloaded_mb: 0, total_mb: 0, speed_mb_s: 0 },
    ],
  },
  workbench: {
    nav: {
      voice: "Voice Input",
      longform: "Longform & Notes",
      snippets: "Glossary & Snippets",
      appearance: "Appearance",
      logs: "History",
      engine: "Local Engine",
    },
    winMinimize: "Minimize",
    winHideToTray: "Hide to system tray",
    winHideTooltip: "Hide to tray (keeps listening to hotkeys)",
    keyPillTooltip: "Click to record hotkey (single modifier like LeftCtrl/RightAlt or combo, Esc to cancel)",
    keyPillRecording: "Press any key...",
    keyPillClearAria: "Clear hotkey",
    templates: [
      { value: "quick_clean", label: "Quick Clean" },
      { value: "detailed_proofread", label: "Detailed Proofread" },
      { value: "meeting_minutes", label: "Meeting Minutes" },
      { value: "formal_report", label: "Email / Report" },
    ],
    toasts: {
      saveFailed: (err: string) => `Save failed: ${err}`,
      hotkeyUpdated: (hk: string) => `Hotkey updated: ${hk}`,
      hotkeyCancelled: "Hotkey recording cancelled",
      hotkeyCleared: "Hotkey cleared",
      captureEnded: (sec: string) => `Recording stopped (${sec}s)`,
      longformStarted: "Longform recording started",
      captureFailed: (err: string) => `Recording failed: ${err}`,
      needInputBeforePolish: "Record audio or enter text first",
      polishDone: (ms: number) => `Polished (${ms} ms)`,
      polishFailed: (err: string) => `Polish failed: ${err}`,
      pastedToCursor: "Inserted at active cursor",
      pasteFailed: (err: string) => `Insert failed: ${err}`,
      hotwordAdded: (w: string) => `Hotword added: ${w}`,
      needSnippetFields: "Please enter both trigger phrase and expanded text",
      snippetAdded: (t: string) => `Snippet added: ${t}`,
      importEmpty: "No valid hotwords or snippets found",
      importDone: (summary: string) => `Imported: ${summary}`,
      importAddedHotwords: (n: number) => `${n} hotword(s) added`,
      importSkippedHotwords: (n: number) => `${n} duplicate hotword(s)`,
      importAddedSnippets: (n: number) => `${n} snippet(s) added`,
      importUpdatedSnippets: (n: number) => `${n} snippet(s) updated`,
      importFailed: (err: string) => `Import failed: ${err}`,
      exportedMd: "Exported Markdown glossary",
      exportFailed: (err: string) => `Export failed: ${err}`,
      asrLangSwitched: "Recognition language updated",
      globalHotkeysOn: "Global hotkeys enabled",
      globalHotkeysOff: "Global hotkeys paused",
      micSelected: (m: string) => `Microphone: ${m}`,
      micAutoReset: "Switched back to auto-detect microphone",
      punctUpdated: "Punctuation style updated",
      copiedClipboard: "Copied to clipboard",
      smartCalcOn: "Smart calculator enabled",
      smartCalcOff: "Smart calculator disabled",
      weatherOn: "Background weather cache enabled",
      weatherOff: "Weather network disabled; running offline",
      weatherCityUpdated: "Weather city updated",
      weatherUpdated: (p: string) => `Weather updated: ${p}`,
      weatherRefreshed: "Weather refreshed",
      weatherRefreshFailed: (err: string) => `Refresh failed: ${err}`,
      outputModeUpdated: "Insertion display mode updated",
      uiLangUpdated: "Interface language updated",
      copiedLog: "Today's log copied",
      llmStarting: "Starting local LLM service...",
      llmStartFailed: (err: string) => `Start failed: ${err}`,
      asrReloaded: "ASR engine reloaded",
      contextCleared: "Context memory cleared",
      advancedSaved: "Advanced configuration saved",
    },
    voice: {
      title: "Voice Input",
      macPermTitle: "macOS Accessibility & Input Monitoring Required",
      macPermDesc:
        "Required for global hotkeys and inserting text into other applications",
      macPermGrant: "Open Accessibility",
      macPermRecheck: "Recheck",
      intro1: "Real-time voice transcription straight to your cursor — fast and 100% offline",
      intro2: "Unlimited continuous dictation with automatic long-audio segmentation",
      intro3: "Supports Chinese, English, and multilingual speech",
      asrAuto: "Auto / Mixed",
      asrZh: "Chinese Prefer",
      asrYue: "Cantonese Prefer",
      asrEn: "English Prefer",
      hotkeysGroup: "Hotkeys",
      toggleAria: "Enable toggle dictation hotkey",
      toggleTitle: "Toggle Dictation",
      toggleDesc: "Press to start continuous dictation; press again or Enter to finish",
      holdAria: "Enable hold-to-talk hotkey",
      holdTitle: "Hold to Speak",
      holdDesc: "Hold key to record, release to polish and insert",
      globalTitle: "Global Hotkeys",
      globalDesc: "Trigger voice input from any application text field",
      micTitle: "Microphone",
      micDesc: "Default audio input device for voice capture",
      micAuto: "Auto Detect",
      micSystemDefaultSuffix: " (Default)",
      punctTitle: "Punctuation & Style",
      punctDesc: "Choose punctuation and local LLM cleanup style",
      punctSmart: "Smart Punctuation",
      punctCasual: "Casual (Trim Trailing Period)",
      punctCleanOnly: "Filler Removal Only",
      punctRaw: "Raw (Fastest, No Punctuation)",
    },
    longform: {
      title: "Longform & Meeting Notes",
      stopRec: "Stop Recording",
      startRec: "Start Recording",
      polishingBtn: "Polishing...",
      polishBtn: "AI Polish",
      rawLabel: "Live Transcript",
      rawPlaceholder: "Click Start Recording, or paste speech transcript text...",
      outputLabel: "Polished Output",
      outputPlaceholder: "Structured output will appear here...",
      copyBtn: "Copy Output",
      pasteBtn: "Insert at Cursor",
      clearBtn: "Clear",
      segmentsTitle: (n: number) => `Segments (${n})`,
    },
    snippets: {
      title: "Glossary & Snippets",
      importBtn: "Import MD / TXT",
      exportBtn: "Export MD",
      snippetsTitle: "Voice Snippets",
      importSnippetsBtn: "Import Snippets",
      snippetsDesc:
        "Replace spoken trigger phrases with predefined text (emails, signatures, links)",
      triggerPlaceholder: "Trigger phrase, e.g. my email",
      contentPlaceholder: "Expanded text, e.g. name@company.com",
      addBtn: "Add",
      enableAria: (t: string) => `Toggle ${t}`,
      deleteBtn: "Delete",
      hotwordsTitle: "Domain Hotwords",
      importHotwordsBtn: "Import Hotwords",
      hotwordsDesc:
        "Boost recognition accuracy for names, projects, and technical terms",
      hotwordPlaceholder: "Add custom term, e.g. ShionType, SenseVoice",
      extGroupTitle: "Smart Extensions",
      smartCalcTitle: "Smart Math Evaluation",
      smartCalcDesc:
        "Automatically evaluates spoken expressions like \"10+21=\" locally",
      weatherTitle: "Weather Variable Cache (Optional Network)",
      weatherFetching: "Enabled · Fetching silently in background...",
      weatherOffDesc:
        "Offline when off; caches weather every 30 min for {{weather}} when on",
      weatherCityTitle: "Default City",
      weatherCityDesc:
        "Enter a city name (e.g. Tokyo, Shanghai) or leave blank for IP-based lookup",
      weatherCityPlaceholder: "Auto (IP)",
      weatherRefreshing: "Refreshing...",
      weatherRefreshBtn: "Refresh",
      guideSummary: "View MD / TXT Import Format & Dynamic Variable Examples",
      guideSample: `## Hotwords
- ShionType
- SenseVoice, Qwen3.5-4B

## Snippets (Supports {{date}} / {{date_cn}} / {{time}} / {{weekday}} / {{tomorrow_cn}} / {{weather}})
| Trigger | Content | Enabled |
| --- | --- | --- |
| daily report | [Daily Report {{date}} {{weekday}}]\\nDone today: | true |
| today date | {{date}} ({{weekday}}) | true |
| my email | name@company.com | true |
- meeting link -> https://meet.example.com/101

Built-in voice commands: date/time queries and weather insertion work automatically.`,
    },
    appearance: {
      title: "Appearance",
      orbTitle: "Clear-Blue Floating Orb",
      orbDesc: "Drag anywhere on screen; voiceprint animates smoothly while speaking",
      orbToggleBtn: "Show / Hide Floating Orb",
      uiLangTitle: "Interface Language",
      uiLangDesc: "Auto-detects OS language by default (Simplified Chinese / English)",
      deliveryTitle: "Live Draft & Insertion Mode",
      deliveryDesc:
        "Shows live draft next to the orb and inserts refined text once you finish",
      deliveryPill: "Orb Draft Bubble (Recommended)",
      deliveryInline: "In-place Backspace Override (Experimental)",
      typingTitle: "Unicode Keystroke Simulation",
      typingDesc:
        "Types directly where supported; switches to clipboard paste for multi-line output",
      delayTitle: "Clipboard Restore Delay (ms)",
      delayDesc: "Used only on clipboard fallback to restore your previous clipboard",
    },
    logs: {
      title: "History",
      defaultPathHint: "Daily Markdown logs stored under logs/",
      refreshBtn: "Refresh",
      copyAllBtn: "Copy All",
      emptyValue: "No voice records today yet. Press your hotkey and say something!",
    },
    engine: {
      title: "Local Engine",
      llmTitle: (model: string) => `Local Polish LLM (${model})`,
      llmOnline: "Running · Local inference server ready",
      llmLoading: "Loading model weights...",
      llmOffline: "Stopped · Click Start to launch local inference server",
      startBtn: "Start",
      stopBtn: "Stop",
      checkBtn: "Check",
      asrTitle: "Local Speech Recognition (ASR)",
      asrUnchecked: "Not checked",
      reloadBtn: "Reload",
      wizardRowTitle: (model: string, backend: string) =>
        `Model Tier & Setup Wizard (${model} · ${backend})`,
      wizardRowDesc:
        "Switch between Light (2B), Standard (4B), and High (9B) Q4_K_M models or backends anytime",
      wizardBtn: "Switch Model / Wizard",
      autoStartTitle: "Launch LLM Server on Startup",
      autoStartDesc: "Starts headless llama-server with prompt context caching",
      contextTitle: "Cross-Turn Context Memory",
      contextActive: (preview: string) => `Current context: ${preview}`,
      contextEmpty: "No active recent context (expires after 3 min)",
      clearBtn: "Clear",
      advancedSummary: "Advanced Paths & Review Workbench Hotkey",
      reviewHotkeyLabel: "Longform Workbench Hotkey",
      llamaBinLabel: "llama-server Binary Path",
      ggufPathLabel: "GGUF Model Path",
      asrDirLabel: "ASR Model Directory",
      serverUrlLabel: "Local Server URL",
      savePathsBtn: "Save Paths",
    },
  },
};

export type AppMessages = typeof ZH_MESSAGES;

export function getMessages(lang: ResolvedLanguage): AppMessages {
  return lang === "zh" ? ZH_MESSAGES : EN_MESSAGES;
}
