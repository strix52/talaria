#!/usr/bin/env python3
"""Compare search_bench JSON results between base and head runs.

Designed for alternating CI runs (base, head, base, head, ...) as well as local
1-vs-1 comparisons. Writes a Markdown summary table when --summary is given
(such as $GITHUB_STEP_SUMMARY) and exits non-zero only on a large, repeated
regression.
"""

from __future__ import annotations

import argparse
import json
import math
import statistics
import sys
from pathlib import Path
from typing import Any


# Threshold defaults:
# - 1.50x median ratio: shared CI runners routinely show 15-30% jitter from
#   noisy neighbors and OS background work; 1.50x clears normal noise while
#   catching real algorithmic or per-candidate regressions.
# - 500 us minimum absolute delta: sub-millisecond queries (100-300 us) can
#   swing 1.5x from a single scheduler preemption with no user-visible impact
#   (500 us is ~3% of a 60 Hz frame).
# - 1.25x per-pair ratio: when multiple alternating (base, head) pairs exist,
#   every pair must also slow down so a single noisy run cannot fail a PR.
DEFAULT_RATIO_THRESHOLD = 1.50
DEFAULT_MIN_DELTA_US = 500.0
DEFAULT_MIN_PAIR_RATIO = 1.25


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Compare search_bench JSON files for base vs head runs."
    )
    parser.add_argument(
        "--head",
        nargs="+",
        required=True,
        help="One or more head benchmark JSON files.",
    )
    parser.add_argument(
        "--base",
        nargs="*",
        default=[],
        help="Zero or more base benchmark JSON files (optional).",
    )
    parser.add_argument(
        "--summary",
        type=Path,
        default=None,
        help="Optional path to write Markdown summary (e.g. $GITHUB_STEP_SUMMARY).",
    )
    parser.add_argument(
        "--ratio-threshold",
        type=float,
        default=DEFAULT_RATIO_THRESHOLD,
        help=f"Fail when head/base median ratio >= this (default: {DEFAULT_RATIO_THRESHOLD}).",
    )
    parser.add_argument(
        "--min-delta-us",
        type=float,
        default=DEFAULT_MIN_DELTA_US,
        help=f"Fail only when head - base >= this in us (default: {DEFAULT_MIN_DELTA_US}).",
    )
    parser.add_argument(
        "--min-pair-ratio",
        type=float,
        default=DEFAULT_MIN_PAIR_RATIO,
        help=f"Every alternating pair must reach this ratio to count as repeated (default: {DEFAULT_MIN_PAIR_RATIO}).",
    )
    return parser.parse_args(argv)


def load_runs(paths: list[str], allow_missing: bool) -> list[dict[str, Any]]:
    runs: list[dict[str, Any]] = []
    missing: list[str] = []
    for raw in paths:
        path = Path(raw)
        if not path.is_file():
            missing.append(raw)
            continue
        with path.open("r", encoding="utf-8") as fh:
            runs.append(json.load(fh))
    if missing and not allow_missing:
        raise FileNotFoundError(f"Missing benchmark JSON file(s): {', '.join(missing)}")
    return runs


def extract_metrics(run: dict[str, Any]) -> dict[str, dict[str, Any]]:
    metrics: dict[str, dict[str, Any]] = {
        "engine_build": {
            "label": "engine_build",
            "api": "new_with_config",
            "median_us": float(run["engine_build"]["median_us"]),
            "p95_us": float(run["engine_build"]["p95_us"]),
            "hits": None,
            "first_result": None,
        }
    }
    for q in run.get("queries", []):
        name = str(q["name"])
        metrics[name] = {
            "label": name,
            "api": str(q.get("api", "")),
            "median_us": float(q["median_us"]),
            "p95_us": float(q["p95_us"]),
            "hits": q.get("hits"),
            "first_result": q.get("first_result"),
        }
    return metrics


def format_us(value: float) -> str:
    return f"{value:.1f}"


def format_delta(delta_us: float, ratio: float) -> str:
    sign = "+" if delta_us >= 0 else ""
    if math.isinf(ratio):
        return f"{sign}{delta_us:.1f} us (inf)"
    return f"{sign}{delta_us:.1f} us ({ratio:.2f}x)"


def render_head_only(head_runs: list[dict[str, Any]]) -> tuple[str, str]:
    extracted = [extract_metrics(r) for r in head_runs]
    names = list(extracted[0].keys())
    n_runs = len(head_runs)

    md_lines = [
        "### Search Benchmark (head only)",
        "",
        f"Base commit has no benchmark data yet; reporting head only ({n_runs} run(s)).",
        "",
        "| Metric | API | Head Median (us) | Head P95 (us) | Hits | First Result |",
        "| --- | --- | ---: | ---: | ---: | --- |",
    ]
    text_lines = [
        f"Search Benchmark (head only, {n_runs} run(s); base missing)",
        "",
        f"{'Metric':<18} {'API':<16} {'Head Med (us)':>13} {'Head P95 (us)':>13} {'Hits':>5}  First Result",
        "-" * 88,
    ]

    for name in names:
        med = statistics.median(run[name]["median_us"] for run in extracted)
        p95 = statistics.median(run[name]["p95_us"] for run in extracted)
        api = extracted[0][name]["api"]
        hits = extracted[0][name]["hits"]
        first = extracted[0][name]["first_result"] or "-"
        hits_str = "-" if hits is None else str(hits)
        md_lines.append(
            f"| `{name}` | `{api}` | {format_us(med)} | {format_us(p95)} | {hits_str} | {first} |"
        )
        text_lines.append(
            f"{name:<18} {api:<16} {format_us(med):>13} {format_us(p95):>13} {hits_str:>5}  {first}"
        )

    return "\n".join(text_lines) + "\n", "\n".join(md_lines) + "\n"


def compare_runs(
    base_runs: list[dict[str, Any]],
    head_runs: list[dict[str, Any]],
    ratio_threshold: float,
    min_delta_us: float,
    min_pair_ratio: float,
) -> tuple[bool, str, str]:
    base_extracted = [extract_metrics(r) for r in base_runs]
    head_extracted = [extract_metrics(r) for r in head_runs]
    names = list(head_extracted[0].keys())
    paired = len(base_extracted) == len(head_extracted) and len(base_extracted) >= 2

    regressions: list[str] = []

    md_lines = [
        "### Search Benchmark (base vs head)",
        "",
        (
            f"Runs: {len(base_runs)} base, {len(head_runs)} head. "
            f"Fail rule: median ratio >= {ratio_threshold:.2f}x and delta >= {min_delta_us:.0f} us"
            + (
                f", repeated across all {len(base_runs)} pairs (>= {min_pair_ratio:.2f}x each)."
                if paired
                else "."
            )
        ),
        "",
        "| Metric | Base Med (us) | Head Med (us) | Head P95 (us) | Delta | Hits | Status |",
        "| --- | ---: | ---: | ---: | ---: | ---: | --- |",
    ]

    text_lines = [
        f"Search Benchmark (base vs head: {len(base_runs)} base, {len(head_runs)} head)",
        "",
        f"{'Metric':<18} {'Base (us)':>10} {'Head (us)':>10} {'P95 (us)':>10} {'Delta':>22} {'Hits':>5}  Status",
        "-" * 92,
    ]

    for name in names:
        head_meds = [run[name]["median_us"] for run in head_extracted]
        head_p95s = [run[name]["p95_us"] for run in head_extracted]
        head_med = statistics.median(head_meds)
        head_p95 = statistics.median(head_p95s)
        hits = head_extracted[0][name]["hits"]
        hits_str = "-" if hits is None else str(hits)

        if not all(name in run for run in base_extracted):
            md_lines.append(
                f"| `{name}` | n/a | {format_us(head_med)} | {format_us(head_p95)} | n/a | {hits_str} | new |"
            )
            text_lines.append(
                f"{name:<18} {'n/a':>10} {format_us(head_med):>10} {format_us(head_p95):>10} {'n/a':>22} {hits_str:>5}  new"
            )
            continue

        base_meds = [run[name]["median_us"] for run in base_extracted]
        base_med = statistics.median(base_meds)
        delta_us = head_med - base_med
        if base_med > 0.0:
            ratio = head_med / base_med
        else:
            ratio = math.inf if head_med > 0.0 else 1.0

        if paired:
            repeated = all(
                (h >= b * min_pair_ratio) and ((h - b) >= (min_delta_us * 0.5))
                for b, h in zip(base_meds, head_meds)
            )
        else:
            repeated = True

        regressed = (ratio >= ratio_threshold) and (delta_us >= min_delta_us) and repeated
        if regressed:
            status = "REGRESSION"
            regressions.append(
                f"{name}: {format_us(base_med)} -> {format_us(head_med)} us ({format_delta(delta_us, ratio)})"
            )
        elif ratio >= ratio_threshold and delta_us >= min_delta_us:
            status = "noisy"
        else:
            status = "ok"

        delta_str = format_delta(delta_us, ratio)
        md_lines.append(
            f"| `{name}` | {format_us(base_med)} | {format_us(head_med)} | {format_us(head_p95)} | {delta_str} | {hits_str} | {status} |"
        )
        text_lines.append(
            f"{name:<18} {format_us(base_med):>10} {format_us(head_med):>10} {format_us(head_p95):>10} {delta_str:>22} {hits_str:>5}  {status}"
        )

    if regressions:
        md_lines.append("")
        md_lines.append("**Regressions detected:**")
        for item in regressions:
            md_lines.append(f"- `{item}`")
        text_lines.append("")
        text_lines.append("Regressions detected:")
        for item in regressions:
            text_lines.append(f"  - {item}")

    return len(regressions) == 0, "\n".join(text_lines) + "\n", "\n".join(md_lines) + "\n"


def write_summary(path: Path, markdown: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a", encoding="utf-8") as fh:
        fh.write(markdown)
        fh.write("\n")


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    head_runs = load_runs(args.head, allow_missing=False)
    base_runs = load_runs(args.base, allow_missing=True) if args.base else []

    if not base_runs:
        text, md = render_head_only(head_runs)
        sys.stdout.write(text)
        if args.summary is not None:
            write_summary(args.summary, md)
        return 0

    passed, text, md = compare_runs(
        base_runs=base_runs,
        head_runs=head_runs,
        ratio_threshold=args.ratio_threshold,
        min_delta_us=args.min_delta_us,
        min_pair_ratio=args.min_pair_ratio,
    )
    sys.stdout.write(text)
    if args.summary is not None:
        write_summary(args.summary, md)
    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
