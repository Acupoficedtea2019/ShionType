#!/usr/bin/env python3
"""
ShionType 30-Sample Speech Recognition Benchmark Dataset Fetcher

Builds 30 reproducible 16 kHz mono PCM WAV audio samples (5 seconds ~ 20 minutes)
paired with human-verified ground truth / manual CC transcripts under:
  benchmarks/dataset/manifest.json
  benchmarks/dataset/audio/<id>.wav

Sources:
  - mteb/fleurs (cmn_hans_cn)            [Clean Mandarin + numbers/dates]
  - CAiRE/ASCEND (main/test)             [Spontaneous ZH-EN code-switching & session]
  - zxsddcs/wenetspeech (test)           [Spoken Mandarin with heavy fillers]
  - lmms-lab/WenetSpeech_temp (dev)      [Contiguous lecture with dates & fillers]
  - AISHELL/AISHELL-4 (test)             [Unedited 30s..20min Mandarin meetings, ch0 + TextGrid]
  - TED.com (manual en VTT CC)           [Verifiable human verbatim CC monologues 35s..14.7m]
"""

from __future__ import annotations

import argparse
import glob
import io
import json
import os
import re
import sys
import time
import wave
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

import av
import imageio_ffmpeg
import numpy as np
import requests
import soundfile as sf
import yt_dlp

# Force UTF-8 console output on Windows
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

SCRIPT_DIR = Path(__file__).resolve().parent
CACHE_DIR = SCRIPT_DIR / "cache"
DATASET_DIR = SCRIPT_DIR / "dataset"
AUDIO_DIR = DATASET_DIR / "audio"
MANIFEST_PATH = DATASET_DIR / "manifest.json"
SAMPLE_RATE = 16_000

HF_ROWS_URL = "https://datasets-server.huggingface.co/rows"
SESSION = requests.Session()
SESSION.headers.update({"User-Agent": "ShionType-Benchmark-Fetcher/1.0"})


def log(msg: str) -> None:
    print(msg, flush=True)


def http_get_with_retry(url: str, params: Optional[dict] = None, stream: bool = False, retries: int = 4, timeout: int = 60) -> requests.Response:
    last_err: Optional[Exception] = None
    for attempt in range(retries):
        try:
            resp = SESSION.get(url, params=params, stream=stream, timeout=timeout)
            if resp.status_code in (429, 500, 502, 503, 504):
                wait = 2.0 * (attempt + 1)
                log(f"  [RETRY] HTTP {resp.status_code} on {url[:70]}... waiting {wait:.0f}s")
                time.sleep(wait)
                continue
            resp.raise_for_status()
            return resp
        except Exception as e:
            last_err = e
            wait = 2.0 * (attempt + 1)
            if attempt + 1 < retries:
                log(f"  [RETRY] {e} -> waiting {wait:.0f}s")
                time.sleep(wait)
    raise RuntimeError(f"GET failed after {retries} attempts for {url}: {last_err}")


def download_file_cached(url: str, dest: Path, label: str) -> Path:
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.is_file() and dest.stat().st_size > 1024:
        return dest
    tmp = dest.with_suffix(dest.suffix + ".part")
    log(f"  [DL] {label} -> {dest.name}")
    resp = http_get_with_retry(url, stream=True, timeout=120)
    total = int(resp.headers.get("content-length") or 0)
    written = 0
    last_pct = -1
    with open(tmp, "wb") as f:
        for chunk in resp.iter_content(chunk_size=1024 * 256):
            if not chunk:
                continue
            f.write(chunk)
            written += len(chunk)
            if total > 0:
                pct = int(written * 100 / total)
                if pct // 20 > last_pct // 20:
                    last_pct = pct
                    log(f"    {dest.name}: {pct}% ({written / 1048576:.1f}/{total / 1048576:.1f} MB)")
    tmp.replace(dest)
    return dest


def frame_to_ch0_mono(frame: av.AudioFrame) -> av.AudioFrame:
    """Extract channel 0 from multi-channel frames to prevent comb-filtering on array mics."""
    n_ch = len(frame.layout.channels)
    if n_ch <= 1:
        return frame
    arr = frame.to_ndarray()
    if frame.format.is_planar:
        ch0 = np.ascontiguousarray(arr[0:1, :])
        layout = "mono"
        fmt_name = frame.format.name
    else:
        # packed shape (1, samples * channels) or (samples, channels)
        if arr.ndim == 2 and arr.shape[0] == 1:
            ch0 = np.ascontiguousarray(arr[:, 0::n_ch])
        elif arr.ndim == 2:
            ch0 = np.ascontiguousarray(arr[:, 0:1].T)
        else:
            ch0 = np.ascontiguousarray(arr[0::n_ch][np.newaxis, :])
        layout = "mono"
        fmt_name = frame.format.name
    mono = av.AudioFrame.from_ndarray(ch0, format=fmt_name, layout=layout)
    mono.sample_rate = frame.sample_rate
    return mono


def decode_media_to_16k_int16(source: Any, ch0_only: bool = True) -> np.ndarray:
    """Decode bytes, BytesIO, or file path to 16 kHz mono int16 numpy array via PyAV."""
    resampler = av.AudioResampler(format="s16", layout="mono", rate=SAMPLE_RATE)
    chunks: List[np.ndarray] = []
    with av.open(source) as container:
        audio_stream = next((s for s in container.streams if s.type == "audio"), None)
        if audio_stream is None:
            raise RuntimeError("No audio stream found")
        for frame in container.decode(audio_stream):
            if ch0_only:
                frame = frame_to_ch0_mono(frame)
            for res_frame in resampler.resample(frame):
                arr = res_frame.to_ndarray()
                chunks.append(arr.reshape(-1).astype(np.int16, copy=False))
        for res_frame in resampler.resample(None):
            arr = res_frame.to_ndarray()
            chunks.append(arr.reshape(-1).astype(np.int16, copy=False))
    if not chunks:
        return np.zeros(0, dtype=np.int16)
    return np.concatenate(chunks)


def write_wav_16k(path: Path, samples_i16: np.ndarray) -> float:
    path.parent.mkdir(parents=True, exist_ok=True)
    pcm = np.ascontiguousarray(samples_i16, dtype=np.int16)
    # Remove any extreme clipping while preserving natural dynamic range
    sf.write(str(path), pcm, SAMPLE_RATE, subtype="PCM_16", format="WAV")
    return float(len(pcm)) / float(SAMPLE_RATE)


def wav_duration_if_valid(path: Path) -> Optional[float]:
    if not path.is_file() or path.stat().st_size < 1024:
        return None
    try:
        with wave.open(str(path), "rb") as w:
            if w.getnchannels() != 1 or w.getframerate() != SAMPLE_RATE or w.getsampwidth() != 2:
                return None
            frames = w.getnframes()
            if frames <= 0:
                return None
            return float(frames) / float(SAMPLE_RATE)
    except Exception:
        return None


def fetch_hf_rows_cached(dataset: str, config: str, split: str, offset: int, length: int) -> dict:
    safe_ds = dataset.replace("/", "__")
    cache_file = CACHE_DIR / "hf" / f"{safe_ds}__{config}__{split}__{offset}_{length}.json"
    if cache_file.is_file():
        return json.loads(cache_file.read_text(encoding="utf-8"))
    resp = http_get_with_retry(
        HF_ROWS_URL,
        params={"dataset": dataset, "config": config, "split": split, "offset": offset, "length": length},
        timeout=30,
    )
    data = resp.json()
    cache_file.parent.mkdir(parents=True, exist_ok=True)
    cache_file.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
    return data


def download_hf_audio_samples(url: str, label: str) -> np.ndarray:
    resp = http_get_with_retry(url, timeout=45)
    return decode_media_to_16k_int16(io.BytesIO(resp.content), ch0_only=True)


# -------------------- AISHELL-4 TextGrid & FLAC Handling --------------------

_AISHELL_NON_SPEECH_RE = re.compile(r"<[^>]*>")


def clean_aishell_text(raw: str) -> str:
    txt = _AISHELL_NON_SPEECH_RE.sub("", raw or "")
    txt = re.sub(r"\s+", " ", txt).strip()
    return txt


def parse_aishell4_textgrid(tg_text: str) -> List[Tuple[float, float, str]]:
    tiers = re.split(r"item \[\d+\]:", tg_text)[1:]
    events: List[Tuple[float, float, str]] = []
    for t in tiers:
        for m in re.finditer(
            r'xmin\s*=\s*([0-9.]+)\s+xmax\s*=\s*([0-9.]+)\s+text\s*=\s*"([^"]*)"',
            t,
        ):
            xmin, xmax, raw = float(m.group(1)), float(m.group(2)), m.group(3)
            cleaned = clean_aishell_text(raw)
            if cleaned and xmax > xmin:
                events.append((xmin, xmax, cleaned))
    events.sort(key=lambda x: (x[0], x[1]))
    return events


def compute_clean_silence_cuts(events: List[Tuple[float, float, str]], min_gap: float = 0.25) -> List[float]:
    """Return timestamps strictly inside non-overlapping silence gaps across all speakers."""
    cuts = [0.0]
    max_end = 0.0
    for xmin, xmax, _ in events:
        if max_end > 0.0 and xmin >= max_end + min_gap:
            cuts.append((max_end + xmin) * 0.5)
        if xmax > max_end:
            max_end = xmax
    if max_end > 0.0:
        cuts.append(max_end + 0.5)
    return cuts


def pick_aishell_slice(
    events: List[Tuple[float, float, str]],
    cuts: List[float],
    target_start: float,
    target_dur: float,
    total_audio_dur: float,
) -> Tuple[float, float, str]:
    """Pick clean silence-bounded [t0, t1] closest to target_start and target_dur."""
    valid_starts = [c for c in cuts if c < total_audio_dur - target_dur * 0.7]
    if not valid_starts:
        valid_starts = [0.0]
    t0 = min(valid_starts, key=lambda c: abs(c - target_start))
    desired_end = min(total_audio_dur, t0 + target_dur)
    valid_ends = [c for c in cuts if c > t0 + max(10.0, target_dur * 0.65) and c <= total_audio_dur]
    if not valid_ends:
        valid_ends = [total_audio_dur]
    t1 = min(valid_ends, key=lambda c: abs(c - desired_end))

    selected_texts = []
    for xmin, xmax, txt in events:
        mid = 0.5 * (xmin + xmax)
        if t0 <= mid <= t1:
            selected_texts.append(txt)
    ref = " ".join(selected_texts).strip()
    if not ref:
        raise RuntimeError(f"Empty AISHELL-4 slice [{t0:.2f}, {t1:.2f}]")
    return t0, t1, ref


def load_aishell4_recording(rec_id: str) -> Tuple[np.ndarray, List[Tuple[float, float, str]], List[float]]:
    tg_url = f"https://huggingface.co/datasets/AISHELL/AISHELL-4/resolve/main/test/TextGrid/{rec_id}.TextGrid"
    flac_url = f"https://huggingface.co/datasets/AISHELL/AISHELL-4/resolve/main/test/wav/{rec_id}.flac"
    tg_path = download_file_cached(tg_url, CACHE_DIR / "aishell4" / f"{rec_id}.TextGrid", f"AISHELL-4 TextGrid {rec_id}")
    flac_path = download_file_cached(flac_url, CACHE_DIR / "aishell4" / f"{rec_id}.flac", f"AISHELL-4 FLAC {rec_id}")
    pcm_cache = CACHE_DIR / "aishell4" / f"{rec_id}_ch0_16k.npy"
    if pcm_cache.is_file():
        pcm = np.load(pcm_cache)
    else:
        log(f"  [DECODE] AISHELL-4 {rec_id} channel 0 -> 16 kHz mono PCM...")
        pcm = decode_media_to_16k_int16(str(flac_path), ch0_only=True)
        np.save(pcm_cache, pcm)
    events = parse_aishell4_textgrid(tg_path.read_text(encoding="utf-8", errors="replace"))
    cuts = compute_clean_silence_cuts(events)
    return pcm, events, cuts


# -------------------- TED.com Manual CC & Audio Handling --------------------

_VTT_TIME_RE = re.compile(r"(\d{2}:\d{2}:\d{2}\.\d{3})\s+-->\s+(\d{2}:\d{2}:\d{2}\.\d{3})")
_STAGE_DIR_RE = re.compile(r"\((?:Applause|Laughter|Music|Cheers|Sighs?|Groans?)\)|\[(?:Applause|Laughter|Music|Inaudible)\]", re.I)


def parse_vtt_ts(ts: str) -> float:
    hh, mm, ss = ts.split(":")
    return int(hh) * 3600.0 + int(mm) * 60.0 + float(ss)


def fetch_ted_intro_offset_sec(aud_m3u8_url: Optional[str]) -> float:
    """Detect whether TED's HLS audio stream prepends a separate intro segment before cue 0."""
    if not aud_m3u8_url:
        return 0.0
    try:
        txt = http_get_with_retry(aud_m3u8_url, timeout=15).text
        lines = txt.splitlines()
        for idx, line in enumerate(lines):
            if "#EXT-X-DISCONTINUITY" in line:
                # sum any EXTINF before the first discontinuity (typically ~3.5s TED intro jingle)
                intro = 0.0
                for prev in lines[:idx]:
                    if prev.startswith("#EXTINF:"):
                        intro += float(prev.split(":", 1)[1].split(",", 1)[0])
                return intro
    except Exception:
        pass
    return 0.0


def parse_ted_vtt_cues(vtt_path: Path, intro_offset_sec: float) -> List[Tuple[float, float, str]]:
    text = vtt_path.read_text(encoding="utf-8", errors="replace")
    raw_cues: List[Tuple[float, float, List[str]]] = []
    cur_start: Optional[float] = None
    cur_end: Optional[float] = None
    cur_lines: List[str] = []

    def flush_cur() -> None:
        nonlocal cur_start, cur_end, cur_lines
        if cur_start is not None and cur_end is not None:
            raw_cues.append((cur_start, cur_end, cur_lines))
        cur_start = None
        cur_end = None
        cur_lines = []

    for raw_line in text.splitlines():
        line = raw_line.strip()
        if not line or line == "WEBVTT" or line.startswith(("NOTE", "STYLE", "REGION", "Kind:", "Language:")):
            continue
        m = _VTT_TIME_RE.search(line)
        if m:
            flush_cur()
            cur_start = parse_vtt_ts(m.group(1)) + intro_offset_sec
            cur_end = parse_vtt_ts(m.group(2)) + intro_offset_sec
            continue
        if cur_start is not None:
            if line.isdigit():
                continue
            cur_lines.append(line)
    flush_cur()

    cues: List[Tuple[float, float, str]] = []
    for t_start, t_end, body_lines in raw_cues:
        if t_end <= t_start + 0.05:
            continue
        body = " ".join(body_lines)
        body = re.sub(r"<[^>]+>", "", body)
        body = _STAGE_DIR_RE.sub("", body)
        body = body.replace("\u00a0", " ")
        body = re.sub(r"\s+", " ", body).strip()
        if not body:
            continue
        # Remove exact or overlapping duplicates across HLS 30s VTT segment joins
        if cues and body == cues[-1][2]:
            cues[-1] = (cues[-1][0], max(cues[-1][1], t_end), body)
            continue
        if cues and t_start <= cues[-1][1] + 0.25 and cues[-1][2].endswith(body):
            cues[-1] = (cues[-1][0], max(cues[-1][1], t_end), cues[-1][2])
            continue
        cues.append((t_start, t_end, body))
    return cues


def load_ted_talk(slug: str) -> Tuple[np.ndarray, List[Tuple[float, float, str]], str, str]:
    """Download TED audio + manual English CC VTT via yt-dlp & cache 16kHz PCM."""
    ted_dir = CACHE_DIR / "ted" / slug
    ted_dir.mkdir(parents=True, exist_ok=True)
    meta_path = ted_dir / "meta.json"
    pcm_path = ted_dir / "audio_16k.npy"
    vtt_matches = glob.glob(str(ted_dir / "*.en.vtt"))

    if meta_path.is_file() and pcm_path.is_file() and vtt_matches:
        meta = json.loads(meta_path.read_text(encoding="utf-8"))
        pcm = np.load(pcm_path)
        cues = parse_ted_vtt_cues(Path(vtt_matches[0]), float(meta.get("intro_offset_sec", 0.0)))
        return pcm, cues, meta["title"], meta["url"]

    url = f"https://www.ted.com/talks/{slug}"
    ff_exe = imageio_ffmpeg.get_ffmpeg_exe()
    log(f"  [DL] TED Talk '{slug}' (audio + manual en VTT)...")

    info_opts = {"quiet": True, "no_warnings": True, "skip_download": True}
    with yt_dlp.YoutubeDL(info_opts) as ydl:
        info = ydl.extract_info(url, download=False)

    aud_m3u8 = next(
        (f.get("url") for f in info.get("formats", []) if "hls-audio0-medium" in f.get("format_id", "")),
        None,
    )
    if not aud_m3u8:
        aud_m3u8 = next(
            (f.get("url") for f in info.get("formats", []) if "hls-audio" in f.get("format_id", "")),
            None,
        )
    intro_offset = fetch_ted_intro_offset_sec(aud_m3u8)

    dl_opts = {
        "quiet": True,
        "no_warnings": True,
        "ffmpeg_location": ff_exe,
        "format": "hls-audio0-medium/hls-audio0-high/bestaudio/best",
        "writesubtitles": True,
        "subtitleslangs": ["en"],
        "subtitlesformat": "vtt",
        "outtmpl": str(ted_dir / "%(id)s.%(ext)s"),
        "retries": 4,
    }
    with yt_dlp.YoutubeDL(dl_opts) as ydl:
        ydl.download([url])

    vtt_matches = glob.glob(str(ted_dir / "*.en.vtt"))
    if not vtt_matches:
        raise RuntimeError(f"TED manual English VTT missing for {slug}")
    media_candidates = [
        Path(p)
        for p in glob.glob(str(ted_dir / "*"))
        if Path(p).suffix.lower() in (".mp4", ".m4a", ".webm", ".opus", ".ts", ".mp3")
    ]
    if not media_candidates:
        raise RuntimeError(f"TED audio file missing for {slug}")

    pcm = decode_media_to_16k_int16(str(media_candidates[0]), ch0_only=True)
    # Cross-check VTT tail vs actual decoded audio length to confirm intro offset
    cues_with_offset = parse_ted_vtt_cues(Path(vtt_matches[0]), intro_offset)
    if cues_with_offset:
        audio_len = len(pcm) / float(SAMPLE_RATE)
        last_cue_end = cues_with_offset[-1][1]
        if last_cue_end > audio_len + 1.5 and intro_offset > 0.0:
            intro_offset = 0.0
            cues_with_offset = parse_ted_vtt_cues(Path(vtt_matches[0]), 0.0)

    np.save(pcm_path, pcm)
    title = info.get("title") or slug.replace("_", " ").title()
    meta_path.write_text(
        json.dumps({"title": title, "url": url, "intro_offset_sec": intro_offset}, ensure_ascii=False, indent=2),
        encoding="utf-8",
    )
    return pcm, cues_with_offset, title, url


def pick_ted_slice(
    pcm: np.ndarray,
    cues: List[Tuple[float, float, str]],
    target_start: float,
    target_dur: float,
    pad_sec: float = 0.35,
) -> Tuple[np.ndarray, str, float]:
    audio_dur = len(pcm) / float(SAMPLE_RATE)
    start_idx = next((i for i, c in enumerate(cues) if c[0] >= target_start), 0)
    t0_speech = cues[start_idx][0]
    t0 = max(0.0, t0_speech - pad_sec)

    chosen = []
    for c in cues[start_idx:]:
        chosen.append(c)
        if c[1] - t0 >= target_dur:
            break
    if not chosen:
        chosen = cues[start_idx : start_idx + 1]
    t1 = min(audio_dur, chosen[-1][1] + pad_sec)
    s0 = int(t0 * SAMPLE_RATE)
    s1 = int(t1 * SAMPLE_RATE)
    sub_pcm = pcm[s0:s1]
    ref = " ".join(c[2] for c in chosen).strip()
    return sub_pcm, ref, float(len(sub_pcm)) / float(SAMPLE_RATE)


# -------------------- 30-Sample Specification & Builder --------------------

@dataclass
class SampleSpec:
    id: str
    title: str
    bucket: str
    category: str
    language: str
    source: str
    expected_pipeline: str
    has_fillers: bool
    tags: List[str]
    kind: str
    params: Dict[str, Any]


def build_30_specs() -> List[SampleSpec]:
    return [
        # ---------------- Bucket XS (3-5s, 6 samples) ----------------
        SampleSpec(
            id="XS01_ascend_mixed_3s",
            title="ASCEND 中英混合超短口语（um 运动啊 ~3.0s）",
            bucket="XS",
            category="code_switch",
            language="mixed",
            source="CAiRE/ASCEND (main/test)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["3s", "code-switch", "fillers"],
            kind="hf_single",
            params={"dataset": "CAiRE/ASCEND", "config": "main", "split": "test", "row_idx": 55},
        ),
        SampleSpec(
            id="XS02_wenet_number_3s",
            title="WenetSpeech 口语数字超短句（前十强 ~3.4s）",
            bucket="XS",
            category="numbers_dates",
            language="zh",
            source="zxsddcs/wenetspeech (test)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["3s", "numbers", "colloquial"],
            kind="hf_single",
            params={"dataset": "zxsddcs/wenetspeech", "config": "default", "split": "test", "row_idx": 8},
        ),
        SampleSpec(
            id="XS03_wenet_stutter_3s",
            title="WenetSpeech 口语口水词+叠词（嗯上上午下午 ~3.6s）",
            bucket="XS",
            category="colloquial_fillers",
            language="zh",
            source="zxsddcs/wenetspeech (test)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["3s", "fillers", "stutter"],
            kind="hf_single",
            params={"dataset": "zxsddcs/wenetspeech", "config": "default", "split": "test", "row_idx": 4},
        ),
        SampleSpec(
            id="XS04_fleurs_clean_3s",
            title="FLEURS 普通话超短句（显然不公平 ~3.7s）",
            bucket="XS",
            category="clean_mandarin",
            language="zh",
            source="mteb/fleurs (cmn_hans_cn/validation)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["3s", "short", "clean"],
            kind="hf_single",
            params={"dataset": "mteb/fleurs", "config": "cmn_hans_cn", "split": "validation", "row_idx": 87},
        ),
        SampleSpec(
            id="XS05_ascend_ism_4s",
            title="ASCEND 中英混杂术语（ISM / Information Systems ~4.0s）",
            bucket="XS",
            category="code_switch",
            language="mixed",
            source="CAiRE/ASCEND (main/test)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["4s", "code-switch", "acronyms"],
            kind="hf_single",
            params={"dataset": "CAiRE/ASCEND", "config": "main", "split": "test", "row_idx": 9},
        ),
        SampleSpec(
            id="XS06_fleurs_clean_4s",
            title="FLEURS 普通话短句（木材非常昂贵 ~4.1s）",
            bucket="XS",
            category="clean_mandarin",
            language="zh",
            source="mteb/fleurs (cmn_hans_cn/validation)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["4s", "short", "clean"],
            kind="hf_single",
            params={"dataset": "mteb/fleurs", "config": "cmn_hans_cn", "split": "validation", "row_idx": 60},
        ),

        # ---------------- Bucket S (5-15s, 8 samples) ----------------
        SampleSpec(
            id="S01_fleurs_zh_clean",
            title="FLEURS 普通话日常短句（篇章告别）",
            bucket="S",
            category="clean_mandarin",
            language="zh",
            source="mteb/fleurs (cmn_hans_cn/test)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["clean", "punctuation"],
            kind="hf_single",
            params={"dataset": "mteb/fleurs", "config": "cmn_hans_cn", "split": "test", "row_idx": 0},
        ),
        SampleSpec(
            id="S02_fleurs_zh_numbers",
            title="FLEURS 普通话数字年份（净空 15 米 / 2011 年 8 月）",
            bucket="S",
            category="numbers_dates",
            language="zh",
            source="mteb/fleurs (cmn_hans_cn/test)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["numbers", "dates", "clean"],
            kind="hf_single",
            params={"dataset": "mteb/fleurs", "config": "cmn_hans_cn", "split": "test", "row_idx": 2},
        ),
        SampleSpec(
            id="S03_fleurs_zh_science",
            title="FLEURS 普通话科普（暗物质）",
            bucket="S",
            category="clean_mandarin",
            language="zh",
            source="mteb/fleurs (cmn_hans_cn/test)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["science", "clean"],
            kind="hf_single",
            params={"dataset": "mteb/fleurs", "config": "cmn_hans_cn", "split": "test", "row_idx": 4},
        ),
        SampleSpec(
            id="S04_fleurs_zh_short",
            title="FLEURS 普通话短句（金属元素）",
            bucket="S",
            category="clean_mandarin",
            language="zh",
            source="mteb/fleurs (cmn_hans_cn/test)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["short", "clean"],
            kind="hf_single",
            params={"dataset": "mteb/fleurs", "config": "cmn_hans_cn", "split": "test", "row_idx": 1},
        ),
        SampleSpec(
            id="S05_ascend_code_switch_1",
            title="ASCEND 自然中英混杂口语（parents / chemistry）",
            bucket="S",
            category="code_switch",
            language="mixed",
            source="CAiRE/ASCEND (main/test)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["code-switch", "bilingual", "fillers"],
            kind="hf_single",
            params={"dataset": "CAiRE/ASCEND", "config": "main", "split": "test", "row_idx": 208},
        ),
        SampleSpec(
            id="S06_ascend_code_switch_2",
            title="ASCEND 自然中英混杂口语（basketball / after class）",
            bucket="S",
            category="code_switch",
            language="mixed",
            source="CAiRE/ASCEND (main/test)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["code-switch", "bilingual", "fillers"],
            kind="hf_single",
            params={"dataset": "CAiRE/ASCEND", "config": "main", "split": "test", "row_idx": 211},
        ),
        SampleSpec(
            id="S07_wenet_fillers_1",
            title="WenetSpeech 口语赘词压力测试（嗯那个这个这个）",
            bucket="S",
            category="colloquial_fillers",
            language="zh",
            source="zxsddcs/wenetspeech (test)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["fillers", "colloquial"],
            kind="hf_single",
            params={"dataset": "zxsddcs/wenetspeech", "config": "default", "split": "test", "row_idx": 0},
        ),
        SampleSpec(
            id="S08_wenet_fillers_2",
            title="WenetSpeech 会议口语（五A五B 字母+数字混说）",
            bucket="S",
            category="colloquial_fillers",
            language="zh",
            source="zxsddcs/wenetspeech (test)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["alphanumeric", "colloquial"],
            kind="hf_single",
            params={"dataset": "zxsddcs/wenetspeech", "config": "default", "split": "test", "row_idx": 11},
        ),

        # ---------------- Bucket M (15-60s, 8 samples) ----------------
        SampleSpec(
            id="M01_fleurs_long_15s",
            title="FLEURS 长句（70多颗剃刀般锋利的牙齿）",
            bucket="M",
            category="numbers_dates",
            language="zh",
            source="mteb/fleurs (cmn_hans_cn/test)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["numbers", "clean"],
            kind="hf_single",
            params={"dataset": "mteb/fleurs", "config": "cmn_hans_cn", "split": "test", "row_idx": 7},
        ),
        SampleSpec(
            id="M02_fleurs_long_18s",
            title="FLEURS 长句（日心说 vs 地心说争论）",
            bucket="M",
            category="clean_mandarin",
            language="zh",
            source="mteb/fleurs (cmn_hans_cn/test)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["long-sentence", "clean"],
            kind="hf_single",
            params={"dataset": "mteb/fleurs", "config": "cmn_hans_cn", "split": "test", "row_idx": 15},
        ),
        SampleSpec(
            id="M03_wenet_lecture_35s",
            title="WenetSpeech 连续金融讲座（约 35s · 含语气词）",
            bucket="M",
            category="lecture_fillers",
            language="zh",
            source="lmms-lab/WenetSpeech_temp (dev 1..7)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["lecture", "fillers", "continuous"],
            kind="hf_concat",
            params={"dataset": "lmms-lab/WenetSpeech_temp", "config": "default", "split": "dev", "row_indices": [1, 2, 3, 4, 5, 6, 7], "pause_sec": 0.25},
        ),
        SampleSpec(
            id="M04_wenet_lecture_46s",
            title="WenetSpeech 连续金融讲座（约 46s · 年份+百分比）",
            bucket="M",
            category="lecture_numbers",
            language="zh",
            source="lmms-lab/WenetSpeech_temp (dev 17..23)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["numbers", "dates", "percent", "fillers"],
            kind="hf_concat",
            params={"dataset": "lmms-lab/WenetSpeech_temp", "config": "default", "split": "dev", "row_indices": [17, 18, 19, 20, 21, 22, 23], "pause_sec": 0.25},
        ),
        SampleSpec(
            id="M05_aishell4_30s",
            title="AISHELL-4 真实会议无剪辑片段（约 30s）",
            bucket="M",
            category="real_meeting",
            language="zh",
            source="AISHELL/AISHELL-4 (L_R003S01C02)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["meeting", "mandarin", "fillers"],
            kind="aishell4",
            params={"rec_id": "L_R003S01C02", "target_start": 20.0, "target_dur": 30.0},
        ),
        SampleSpec(
            id="M06_aishell4_52s",
            title="AISHELL-4 真实会议无剪辑片段（约 52s）",
            bucket="M",
            category="real_meeting",
            language="zh",
            source="AISHELL/AISHELL-4 (L_R003S02C02)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["meeting", "mandarin", "fillers"],
            kind="aishell4",
            params={"rec_id": "L_R003S02C02", "target_start": 43.0, "target_dur": 52.0},
        ),
        SampleSpec(
            id="M07_ted_kaifu_35s",
            title="TED 人工 CC · 李开复《AI 如何拯救人性》开场（约 35s）",
            bucket="M",
            category="ted_manual_cc",
            language="en",
            source="TED.com (kai_fu_lee_how_ai_can_save_our_humanity)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["ted", "manual-cc", "english", "dates"],
            kind="ted_slice",
            params={"slug": "kai_fu_lee_how_ai_can_save_our_humanity", "target_start": 0.0, "target_dur": 35.0},
        ),
        SampleSpec(
            id="M08_ted_yanglan_55s",
            title="TED 人工 CC · 杨澜《塑造中国的新生代》片段（约 55s）",
            bucket="M",
            category="ted_manual_cc",
            language="en",
            source="TED.com (yang_lan_the_generation_that_s_remaking_china)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["ted", "manual-cc", "english"],
            kind="ted_slice",
            params={"slug": "yang_lan_the_generation_that_s_remaking_china", "target_start": 60.0, "target_dur": 55.0},
        ),

        # ---------------- Bucket L (1-3min, 7 samples) ----------------
        SampleSpec(
            id="L01_ascend_bilingual_80s",
            title="ASCEND 连续双语会话拼接（约 80s · 中英混合长段落）",
            bucket="L",
            category="code_switch_long",
            language="mixed",
            source="CAiRE/ASCEND (main/test session 1)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["code-switch", "long", "tail-risk"],
            kind="ascend_session",
            params={"session_id": "1", "target_dur": 80.0, "pause_sec": 0.25},
        ),
        SampleSpec(
            id="L02_aishell4_75s",
            title="AISHELL-4 真实会议无剪辑片段（约 75s）",
            bucket="L",
            category="real_meeting",
            language="zh",
            source="AISHELL/AISHELL-4 (L_R003S01C02)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["meeting", "long", "tail-risk"],
            kind="aishell4",
            params={"rec_id": "L_R003S01C02", "target_start": 106.0, "target_dur": 75.0},
        ),
        SampleSpec(
            id="L03_aishell4_110s",
            title="AISHELL-4 真实会议无剪辑片段（约 110s）",
            bucket="L",
            category="real_meeting",
            language="zh",
            source="AISHELL/AISHELL-4 (L_R003S02C02)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["meeting", "long", "tail-risk"],
            kind="aishell4",
            params={"rec_id": "L_R003S02C02", "target_start": 150.0, "target_dur": 110.0},
        ),
        SampleSpec(
            id="L04_aishell4_145s",
            title="AISHELL-4 真实会议无剪辑片段（约 145s / 2.4m）",
            bucket="L",
            category="real_meeting",
            language="zh",
            source="AISHELL/AISHELL-4 (L_R003S01C02)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["meeting", "long", "tail-risk"],
            kind="aishell4",
            params={"rec_id": "L_R003S01C02", "target_start": 250.0, "target_dur": 145.0},
        ),
        SampleSpec(
            id="L05_aishell4_175s",
            title="AISHELL-4 真实会议无剪辑片段（约 175s / 2.9m · 接近 Quick 180s 上限）",
            bucket="L",
            category="real_meeting",
            language="zh",
            source="AISHELL/AISHELL-4 (L_R003S02C02)",
            expected_pipeline="quick",
            has_fillers=True,
            tags=["meeting", "boundary-180s", "tail-risk"],
            kind="aishell4",
            params={"rec_id": "L_R003S02C02", "target_start": 320.0, "target_dur": 175.0},
        ),
        SampleSpec(
            id="L06_ted_yanglan_90s",
            title="TED 人工 CC · 杨澜演讲片段（约 90s）",
            bucket="L",
            category="ted_manual_cc",
            language="en",
            source="TED.com (yang_lan_the_generation_that_s_remaking_china)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["ted", "manual-cc", "english"],
            kind="ted_slice",
            params={"slug": "yang_lan_the_generation_that_s_remaking_china", "target_start": 200.0, "target_dur": 90.0},
        ),
        SampleSpec(
            id="L07_ted_anti_160s",
            title="TED 人工 CC · Michael Anti 演讲片段（约 160s / 2.7m）",
            bucket="L",
            category="ted_manual_cc",
            language="en",
            source="TED.com (michael_anti_behind_the_great_firewall_of_china)",
            expected_pipeline="quick",
            has_fillers=False,
            tags=["ted", "manual-cc", "english", "long"],
            kind="ted_slice",
            params={"slug": "michael_anti_behind_the_great_firewall_of_china", "target_start": 90.0, "target_dur": 160.0},
        ),

        # ---------------- Bucket XL (3-5min, 3 samples) ----------------
        SampleSpec(
            id="XL01_aishell4_210s",
            title="AISHELL-4 长会议切片（约 3.5 分钟 / 210s）",
            bucket="XL",
            category="long_meeting",
            language="zh",
            source="AISHELL/AISHELL-4 (L_R003S01C02)",
            expected_pipeline="meeting",
            has_fillers=True,
            tags=["long-form", "3.5min", "meeting-vad"],
            kind="aishell4",
            params={"rec_id": "L_R003S01C02", "target_start": 450.0, "target_dur": 210.0},
        ),
        SampleSpec(
            id="XL02b_ted_kaifu_270s",
            title="TED 人工 CC · 李开复英文独白切片（约 4.5 分钟 / 270s）",
            bucket="XL",
            category="ted_manual_cc_long",
            language="en",
            source="TED.com (kai_fu_lee_how_ai_can_save_our_humanity)",
            expected_pipeline="meeting",
            has_fillers=False,
            tags=["ted", "manual-cc", "4.5min", "monologue"],
            kind="ted_slice",
            params={"slug": "kai_fu_lee_how_ai_can_save_our_humanity", "target_start": 120.0, "target_dur": 270.0},
        ),
        SampleSpec(
            id="XL02_aishell4_300s",
            title="AISHELL-4 长会议切片（约 5 分钟 / 300s）",
            bucket="XL",
            category="long_meeting",
            language="zh",
            source="AISHELL/AISHELL-4 (L_R003S02C02)",
            expected_pipeline="meeting",
            has_fillers=True,
            tags=["long-form", "5min", "meeting-vad"],
            kind="aishell4",
            params={"rec_id": "L_R003S02C02", "target_start": 500.0, "target_dur": 300.0},
        ),

        # ---------------- Bucket XXL (8-20min optional stress, 5 samples) ----------------
        SampleSpec(
            id="XL03_ted_anti_480s",
            title="TED 人工 CC · 英文长独白压测（约 8 分钟 / 480s）",
            bucket="XXL",
            category="ted_manual_cc_long",
            language="en",
            source="TED.com (michael_anti_behind_the_great_firewall_of_china)",
            expected_pipeline="meeting",
            has_fillers=False,
            tags=["ted", "manual-cc", "8min", "stress-test"],
            kind="ted_slice",
            params={"slug": "michael_anti_behind_the_great_firewall_of_china", "target_start": 260.0, "target_dur": 480.0},
        ),
        SampleSpec(
            id="XL04_aishell4_600s",
            title="AISHELL-4 长会议压测（约 10 分钟 / 600s）",
            bucket="XXL",
            category="long_meeting",
            language="zh",
            source="AISHELL/AISHELL-4 (L_R003S01C02)",
            expected_pipeline="meeting",
            has_fillers=True,
            tags=["long-form", "10min", "stress-test"],
            kind="aishell4",
            params={"rec_id": "L_R003S01C02", "target_start": 700.0, "target_dur": 600.0},
        ),
        SampleSpec(
            id="XL05_ted_kaifu_full_880s",
            title="TED 人工 CC · 李开复完整演讲压测（约 14.7 分钟）",
            bucket="XXL",
            category="ted_manual_cc_long",
            language="en",
            source="TED.com (kai_fu_lee_how_ai_can_save_our_humanity)",
            expected_pipeline="meeting",
            has_fillers=False,
            tags=["ted", "manual-cc", "15min", "stress-test"],
            kind="ted_full",
            params={"slug": "kai_fu_lee_how_ai_can_save_our_humanity"},
        ),
        SampleSpec(
            id="XL06_aishell4_900s",
            title="AISHELL-4 长会议压测（约 15 分钟 / 900s）",
            bucket="XXL",
            category="long_meeting",
            language="zh",
            source="AISHELL/AISHELL-4 (L_R003S02C02)",
            expected_pipeline="meeting",
            has_fillers=True,
            tags=["long-form", "15min", "stress-test"],
            kind="aishell4",
            params={"rec_id": "L_R003S02C02", "target_start": 850.0, "target_dur": 900.0},
        ),
        SampleSpec(
            id="XL07_aishell4_1200s",
            title="AISHELL-4 超长会议极限压测（约 20 分钟 / 1200s）",
            bucket="XXL",
            category="long_meeting",
            language="zh",
            source="AISHELL/AISHELL-4 (L_R003S01C02)",
            expected_pipeline="meeting",
            has_fillers=True,
            tags=["long-form", "20min", "stress-test"],
            kind="aishell4",
            params={"rec_id": "L_R003S01C02", "target_start": 900.0, "target_dur": 1200.0},
        ),
    ]


def get_hf_row_field_text(dataset: str, row: dict) -> str:
    if dataset == "mteb/fleurs":
        return (row.get("raw_transcription") or row.get("transcription") or "").strip()
    if dataset == "CAiRE/ASCEND":
        return (row.get("transcription") or "").strip()
    return (row.get("text") or row.get("transcription") or "").strip()


def materialize_sample(
    spec: SampleSpec,
    aishell_cache: Dict[str, Tuple[np.ndarray, List[Tuple[float, float, str]], List[float]]],
    ted_cache: Dict[str, Tuple[np.ndarray, List[Tuple[float, float, str]], str, str]],
) -> Tuple[float, str, str]:
    wav_path = AUDIO_DIR / f"{spec.id}.wav"

    if spec.kind == "hf_single":
        p = spec.params
        data = fetch_hf_rows_cached(p["dataset"], p["config"], p["split"], int(p["row_idx"]), 1)
        row = data["rows"][0]["row"]
        ref_text = get_hf_row_field_text(p["dataset"], row)
        src_url = f"https://huggingface.co/datasets/{p['dataset']}"
        pcm = download_hf_audio_samples(row["audio"][0]["src"], spec.id)
        dur = write_wav_16k(wav_path, pcm)
        return dur, ref_text, src_url

    if spec.kind == "hf_concat":
        p = spec.params
        indices: List[int] = p["row_indices"]
        min_idx, max_idx = min(indices), max(indices)
        data = fetch_hf_rows_cached(p["dataset"], p["config"], p["split"], min_idx, max_idx - min_idx + 1)
        row_map = {r["row_idx"]: r["row"] for r in data["rows"]}
        pause = np.zeros(int(float(p["pause_sec"]) * SAMPLE_RATE), dtype=np.int16)
        parts: List[np.ndarray] = []
        texts: List[str] = []
        for i, ridx in enumerate(indices):
            row = row_map[ridx]
            txt = get_hf_row_field_text(p["dataset"], row)
            if txt:
                texts.append(txt)
            seg_pcm = download_hf_audio_samples(row["audio"][0]["src"], f"{spec.id}_{ridx}")
            parts.append(seg_pcm)
            if i + 1 < len(indices):
                parts.append(pause)
        dur = write_wav_16k(wav_path, np.concatenate(parts))
        return dur, "".join(texts), f"https://huggingface.co/datasets/{p['dataset']}"

    if spec.kind == "ascend_session":
        p = spec.params
        target_sid = str(p["session_id"])
        target_dur = float(p["target_dur"])
        pause = np.zeros(int(float(p["pause_sec"]) * SAMPLE_RATE), dtype=np.int16)
        rows_collected: List[dict] = []
        for off in range(0, 400, 100):
            batch = fetch_hf_rows_cached("CAiRE/ASCEND", "main", "test", off, 100)
            for item in batch.get("rows", []):
                rv = item["row"]
                if str(rv.get("session_id")) == target_sid and len((rv.get("transcription") or "").strip()) >= 4:
                    rows_collected.append(rv)
        # Pick mixed-heavy window or sequential turns up to target_dur
        parts: List[np.ndarray] = []
        texts: List[str] = []
        acc_dur = 0.0
        for rv in rows_collected:
            d = float(rv.get("duration") or 0.0)
            if d < 1.2:
                continue
            seg_pcm = download_hf_audio_samples(rv["audio"][0]["src"], spec.id)
            parts.append(seg_pcm)
            parts.append(pause)
            texts.append(rv["transcription"].strip())
            acc_dur += float(len(seg_pcm)) / float(SAMPLE_RATE) + float(p["pause_sec"])
            if acc_dur >= target_dur:
                break
        if parts and np.array_equal(parts[-1], pause):
            parts.pop()
        dur = write_wav_16k(wav_path, np.concatenate(parts))
        return dur, " ".join(texts), "https://huggingface.co/datasets/CAiRE/ASCEND"

    if spec.kind == "aishell4":
        rec_id = spec.params["rec_id"]
        if rec_id not in aishell_cache:
            aishell_cache[rec_id] = load_aishell4_recording(rec_id)
        pcm, events, cuts = aishell_cache[rec_id]
        total_dur = len(pcm) / float(SAMPLE_RATE)
        t0, t1, ref_text = pick_aishell_slice(
            events,
            cuts,
            float(spec.params["target_start"]),
            float(spec.params["target_dur"]),
            total_dur,
        )
        s0 = max(0, int(t0 * SAMPLE_RATE))
        s1 = min(len(pcm), int(t1 * SAMPLE_RATE))
        dur = write_wav_16k(wav_path, pcm[s0:s1])
        return dur, ref_text, "https://huggingface.co/datasets/AISHELL/AISHELL-4"

    if spec.kind in ("ted_slice", "ted_full"):
        slug = spec.params["slug"]
        if slug not in ted_cache:
            ted_cache[slug] = load_ted_talk(slug)
        pcm, cues, _, ted_url = ted_cache[slug]
        if spec.kind == "ted_full":
            ref_text = " ".join(c[2] for c in cues).strip()
            dur = write_wav_16k(wav_path, pcm)
            return dur, ref_text, ted_url
        sub_pcm, ref_text, _ = pick_ted_slice(
            pcm,
            cues,
            float(spec.params["target_start"]),
            float(spec.params["target_dur"]),
        )
        dur = write_wav_16k(wav_path, sub_pcm)
        return dur, ref_text, ted_url

    raise RuntimeError(f"Unknown sample kind: {spec.kind}")


def verify_existing_manifest() -> int:
    if not MANIFEST_PATH.is_file():
        log(f"[ERR] Manifest not found: {MANIFEST_PATH}")
        return 1
    manifest = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
    samples = manifest.get("samples", [])
    ok = 0
    for s in samples:
        p = DATASET_DIR / s["audio_rel_path"]
        d = wav_duration_if_valid(p)
        if d is not None and (s.get("reference_text") or "").strip():
            ok += 1
        else:
            log(f"[MISSING/INVALID] {s.get('id')} -> {p}")
    log(f"[VERIFY] {ok}/{len(samples)} samples valid, total {manifest.get('total_duration_sec', 0):.1f}s")
    return 0 if ok == len(samples) and len(samples) == 37 else 1


def main() -> int:
    parser = argparse.ArgumentParser(description="Fetch 37-sample ShionType Speech Benchmark dataset (3s ~ 5min core + XXL stress)")
    parser.add_argument("--force", action="store_true", help="Re-build all WAV files and manifest")
    parser.add_argument("--verify-only", action="store_true", help="Only verify existing dataset & manifest")
    args = parser.parse_args()

    if args.verify_only:
        return verify_existing_manifest()

    DATASET_DIR.mkdir(parents=True, exist_ok=True)
    AUDIO_DIR.mkdir(parents=True, exist_ok=True)
    CACHE_DIR.mkdir(parents=True, exist_ok=True)

    existing_map: Dict[str, dict] = {}
    if MANIFEST_PATH.is_file() and not args.force:
        try:
            old = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
            for item in old.get("samples", []):
                existing_map[item["id"]] = item
        except Exception:
            existing_map = {}

    specs = build_30_specs()
    aishell_cache: Dict[str, Any] = {}
    ted_cache: Dict[str, Any] = {}
    entries: List[dict] = []

    log(f"[FETCH] Preparing {len(specs)} real human-CC/transcribed benchmark samples (3s ~ 5min core + XXL stress)...")

    for idx, spec in enumerate(specs, start=1):
        wav_path = AUDIO_DIR / f"{spec.id}.wav"
        existing = existing_map.get(spec.id)
        existing_dur = wav_duration_if_valid(wav_path) if not args.force else None
        if existing and existing_dur is not None and (existing.get("reference_text") or "").strip():
            existing["duration_sec"] = round(existing_dur, 2)
            existing["bucket"] = spec.bucket
            existing["title"] = spec.title
            existing["tags"] = spec.tags
            existing["expected_pipeline"] = spec.expected_pipeline
            existing["has_fillers"] = spec.has_fillers
            entries.append(existing)
            log(f"[FETCH] [{idx:02d}/{len(specs)}] CACHED {spec.id} ({existing_dur:.1f}s, {spec.bucket})")
            continue

        log(f"[FETCH] [{idx:02d}/{len(specs)}] Building {spec.id} ({spec.bucket})...")
        dur, ref_text, src_url = materialize_sample(spec, aishell_cache, ted_cache)
        entry = {
            "id": spec.id,
            "title": spec.title,
            "bucket": spec.bucket,
            "category": spec.category,
            "language": spec.language,
            "source": spec.source,
            "source_url": src_url,
            "license_note": "Public open ASR corpus / official TED CC for offline evaluation",
            "expected_pipeline": spec.expected_pipeline,
            "duration_sec": round(dur, 2),
            "audio_rel_path": f"audio/{spec.id}.wav",
            "reference_text": ref_text,
            "has_fillers": spec.has_fillers,
            "tags": spec.tags,
        }
        entries.append(entry)
        log(f"  [OK] {spec.id}: {dur:.2f}s, ref_chars={len(ref_text)}")

    total_dur = round(sum(e["duration_sec"] for e in entries), 2)
    manifest = {
        "version": "1.0.0",
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "total_samples": len(entries),
        "total_duration_sec": total_dur,
        "buckets": {
            b: sum(1 for e in entries if e["bucket"] == b) for b in ("XS", "S", "M", "L", "XL", "XXL")
        },
        "samples": entries,
    }
    MANIFEST_PATH.write_text(json.dumps(manifest, ensure_ascii=False, indent=2), encoding="utf-8")
    log(
        f"[DONE] Dataset ready: {len(entries)} samples, total duration {total_dur/60.0:.1f} min -> {MANIFEST_PATH}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
