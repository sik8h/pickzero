#!/usr/bin/env python3
"""홀드아웃 유사도 게이트 계산·재현 (표준 라이브러리만 사용).

규칙(README '홀드아웃 유사도 게이트 규칙'):
- 문자 n-gram(2~4) TF-IDF 코사인. TF는 1+ln(tf), IDF는
  ln((1+N)/(1+df))+1, 벡터 L2 정규화, 소문자화 외 정규화 없음.
- IDF 적합 코퍼스: 참조 코퍼스 + 후보 전체.
- 후보별 최대 유사도가 0.5 미만인 문항만 채택한다(홀드아웃10·11은
  분야별 상한 없이 통과분 전부를 채택했다).

홀드아웃10·11 실제 참조 코퍼스(2026-12-18 독립검토 지적으로 현행화):
측정 당시 참조는 아래 두 부분의 합이었다. 이 스크립트는 그 구성을
그대로 재현한다.
  1. 그 시점에 존재한 기존 평가 문항 전부
     (src-tauri/src/eval_questions*.json의 prompt).
     홀드아웃10: 개발 120 + 홀드아웃1~9(60*7+86+86) = 712문항.
     홀드아웃11: 위 712 + 홀드아웃10 채택 82 = 794문항.
  2. classify_proto.rs 파일 전체에서 정규식 "[^"\\\\]{6,}" 로 뽑은
     문자열 중 한국어를 포함한 것 460개.
     한계(프로토타입 전수가 아니다): 분야 코드 "math"(4자)가 {6,}
     조건에 걸려 따옴표 짝이 뒤집히므로, 프로토타입 762문장 중
     앞부분 454문장만 들어가고 뒤쪽 308문장(math 분야부터)은
     빠졌으며, 코드·주석 조각 6개가 함께 들어갔다. 즉 게이트는
     프로토타입 후반부와 닮은 후보를 걸러내지 못할 수 있다.
     전체 참조(프로토타입 762 전수) 기준 민감도는 --sensitivity로
     계산해 기록만 한다(채택 세트를 사후에 바꾸지 않는다).
  합계: 홀드아웃10 참조 712+460=1,172, 홀드아웃11 참조
  794+460=1,254로 기록값(eval_holdout1{0,1}_gate.json)과 같다.

재현 정확도: 이 스크립트로 후보 원문(eval_holdout1{0,1}_candidates.json)
을 다시 계산하면 탈락·채택 수와 채택분 최대값은 기록과 같고,
문항별 max_sim은 대부분 소수 4자리까지 같으나 일부는 최대
0.0004까지 어긋난다(측정 당시 계산 코드가 저장소에 남지 않아
어긋남의 원인은 미확인이다. 판정 경계 0.5를 넘나드는 문항은
없어 채택 집합은 기록과 동일하다). --reproduce가 이 대조를 찍는다.

사용법:
  python3 tools/holdout_gate.py --reproduce 10   # 기록 대조
  python3 tools/holdout_gate.py --reproduce 11
  python3 tools/holdout_gate.py --sensitivity 11 # 전체 참조 민감도

종료코드: 0=통과, 1=게이트 탈락 후보 존재(후보 모드) 또는 재현 대조
불일치(채택·탈락 집합/개수 어긋남, 문항별 차이 0.0004 초과),
2=인자 오류(argparse). --sensitivity는 기록용 계산이라 0으로 끝난다.
예외(파일 없음 등)는 트레이스백과 함께 1로 끝난다.
  python3 tools/holdout_gate.py 후보.json --ref-upto 10 [-o 결과.json]
  후보.json 형식: [{"id": "...", "category": "code:generate",
                    "text": "..."}]  (prompt 필드도 허용)
  --ref-upto N: 참조 평가 문항을 홀드아웃N까지로 제한한다
  (생략하면 현존 파일 전부). --full-prototypes를 주면 참조의
  프로토타입 부분을 정규식 추출 460개 대신 PROTOTYPES 762문장
  전수로 바꾼다(민감도 계산용).

홀드아웃6·7 재현 한계(기존 기록 유지):
홀드아웃6은 후보 원문이 보존되지 않아 기록 수치(채택분 최대
0.4983·중앙값 0.2184)의 비트 단위 재현이 안 된다. 홀드아웃7은
참조 948문서(기존 480+프로토타입 468) 기준 기록이
eval_holdout7_gate.json에 있고, 이 스크립트의 현행 참조 구성과는
다르다(그 시기 구성은 위 홀드아웃10·11 방식과 별개다).
"""
import argparse
import json
import math
import re
import statistics
import sys
from collections import Counter, defaultdict
from pathlib import Path

APP = Path(__file__).resolve().parent.parent
SRC = APP / "src-tauri" / "src"
THRESHOLD = 0.5


def eval_files(upto=None):
    """기존 평가 문항 파일 목록(개발셋 + 홀드아웃1..upto)."""
    files = ["eval_questions.json", "eval_questions_holdout.json"]
    n = 2
    while True:
        name = f"eval_questions_holdout{n}.json"
        if upto is not None and n > upto:
            break
        if not (SRC / name).exists():
            break
        files.append(name)
        n += 1
    return files


def eval_prompts(upto=None):
    docs = []
    counts = {}
    for name in eval_files(upto):
        items = json.loads((SRC / name).read_text(encoding="utf-8"))
        counts[name] = len(items)
        docs += [q["prompt"] for q in items]
    return docs, counts


def regex_strings():
    """측정 당시 방식: classify_proto.rs 전체에서 정규식으로 추출.

    "[^"\\\\]{6,}" 에 걸리는 문자열 중 한국어를 포함한 것만 남긴다.
    분야 코드 "math"(4자)에서 따옴표 짝이 뒤집혀 프로토타입
    762문장 중 454문장만 잡히고 코드·주석 조각이 섞인다.
    """
    src = (SRC / "classify_proto.rs").read_text(encoding="utf-8")
    return [s for s in re.findall(r'"([^"\\]{6,})"', src)
            if re.search(r"[가-힣]", s)]


def full_prototypes():
    """PROTOTYPES 상수의 예시문장 전수(762문장). 민감도 계산용."""
    src = (SRC / "classify_proto.rs").read_text(encoding="utf-8")
    section = src.split("pub const PROTOTYPES", 1)[1].split(
        "const SUFFIXES", 1)[0]
    strings = re.findall(r'"((?:[^"\\]|\\.)*)"', section)
    codes = {s for s in strings if re.fullmatch(r"[a-z]+(:[a-z-]+)?", s)}
    return [s for s in strings if s not in codes]


def reference_corpus(upto=None, full=False):
    docs, counts = eval_prompts(upto)
    if full:
        proto = full_prototypes()
        proto_desc = (f"classify_proto.rs PROTOTYPES 전수 {len(proto)}문장"
                      "(민감도 계산용, 측정 당시 참조 아님)")
    else:
        proto = regex_strings()
        proto_desc = (
            f'classify_proto.rs 정규식 "[^"\\\\]{{6,}}" 한국어 포함 추출 '
            f"{len(proto)}개(프로토타입 762문장 중 454문장 + 코드·주석 "
            "조각 6개, 뒤쪽 308문장 누락 — 전수 아님)")
    corpus = {
        "eval_items": len(docs),
        "eval_files": counts,
        "prototype_part": len(proto),
        "prototype_part_desc": proto_desc,
        "total": len(docs) + len(proto),
    }
    return docs + proto, corpus


def grams(text):
    t = text.lower()
    counts = Counter()
    for n in (2, 3, 4):
        for i in range(len(t) - n + 1):
            counts[t[i:i + n]] += 1
    return counts


def max_similarities(ref, candidates):
    all_docs = ref + [c["text"] for c in candidates]
    gram_counts = [grams(d) for d in all_docs]
    n_docs = len(gram_counts)
    df = Counter()
    for counts in gram_counts:
        df.update(counts.keys())

    def vec(counts):
        v = {
            g: (1 + math.log(tf)) * (math.log((1 + n_docs) / (1 + df[g])) + 1)
            for g, tf in counts.items()
        }
        norm = math.sqrt(sum(x * x for x in v.values())) or 1.0
        return {g: x / norm for g, x in v.items()}

    inverted = defaultdict(list)
    for i, counts in enumerate(gram_counts[:len(ref)]):
        for g, x in vec(counts).items():
            inverted[g].append((i, x))
    sims = []
    for counts in gram_counts[len(ref):]:
        acc = defaultdict(float)
        for g, x in vec(counts).items():
            for i, y in inverted.get(g, []):
                acc[i] += x * y
        sims.append(max(acc.values()) if acc else 0.0)
    return sims


def normalize_candidates(raw):
    out = []
    for c in raw:
        out.append({
            "id": c["id"],
            "category": c["category"],
            "text": c.get("text") or c["prompt"],
        })
    return out


def run(candidates, upto=None, full=False):
    ref, corpus = reference_corpus(upto, full)
    sims = max_similarities(ref, candidates)
    scored = [
        {"id": c["id"], "category": c["category"], "max_sim": round(s, 4)}
        for c, s in zip(candidates, sims)
    ]
    passed = [s for s in scored if s["max_sim"] < THRESHOLD]
    failed = [s for s in scored if s["max_sim"] >= THRESHOLD]
    sel_sims = [s["max_sim"] for s in passed]
    return {
        "method": "char ngram 2-4 TF-IDF cosine, tf=1+ln(tf), "
                  "idf=ln((1+N)/(1+df))+1, fit=reference+candidates",
        "reference_docs": len(ref),
        "reference_corpus": corpus,
        "limitations": (
            "참조 프로토타입 부분은 정규식 추출이라 프로토타입 762문장 "
            "전수가 아니다(454문장만 포함, 308문장 누락, 코드·주석 "
            "조각 6개 혼입). 게이트가 프로토타입 후반부와 닮은 후보를 "
            "걸러내지 못할 수 있다."
            if not full else
            "민감도 계산용 전체 참조다. 측정 당시 게이트 참조가 아니며, "
            "채택 세트를 이 결과로 사후 변경하지 않는다."),
        "threshold": THRESHOLD,
        "candidates": len(candidates),
        "failed": len(failed),
        "selected": len(passed),
        "sel_max": max(sel_sims) if sel_sims else None,
        "sel_median": round(statistics.median(sel_sims), 4) if sel_sims else None,
        "per_item": passed,
        "failed_items": failed,
    }


def reproduce(n):
    """홀드아웃n 기록(eval_holdout{n}_gate.json)과 재계산 대조."""
    candidates = normalize_candidates(json.loads(
        (APP / f"eval_holdout{n}_candidates.json").read_text(encoding="utf-8")))
    recorded = json.loads(
        (APP / f"eval_holdout{n}_gate.json").read_text(encoding="utf-8"))
    result = run(candidates, upto=n - 1)
    rec = {x["id"]: x["max_sim"]
           for x in recorded["per_item"] + recorded["failed_items"]}
    mine = {x["id"]: x["max_sim"]
            for x in result["per_item"] + result["failed_items"]}
    diffs = {i: round(abs(mine[i] - rec[i]), 4) for i in rec}
    summary = {
        "holdout": n,
        "reference_docs": result["reference_docs"],
        "reference_corpus": result["reference_corpus"],
        "candidates": result["candidates"],
        "failed": result["failed"],
        "selected": result["selected"],
        "sel_max": result["sel_max"],
        "sel_median": result["sel_median"],
        "recorded": {k: recorded[k] for k in
                     ("reference_docs", "candidates", "failed", "selected",
                      "sel_max", "sel_median")},
        "selected_ids_match_recorded":
            [x["id"] for x in result["per_item"]]
            == [x["id"] for x in recorded["per_item"]],
        "failed_ids_match_recorded":
            [x["id"] for x in result["failed_items"]]
            == [x["id"] for x in recorded["failed_items"]],
        "per_item_exact_4dp": sum(1 for d in diffs.values() if d == 0),
        "per_item_max_diff": max(diffs.values()),
        "per_item_diff_over_0": {i: d for i, d in diffs.items() if d > 0},
    }
    return summary


def sensitivity(n):
    """전체 참조(프로토타입 762 전수) 기준 민감도. 기록만 하고
    채택 세트는 바꾸지 않는다."""
    candidates = normalize_candidates(json.loads(
        (APP / f"eval_holdout{n}_candidates.json").read_text(encoding="utf-8")))
    recorded = json.loads(
        (APP / f"eval_holdout{n}_gate.json").read_text(encoding="utf-8"))
    selected_ids = [x["id"] for x in recorded["per_item"]]
    result = run(candidates, upto=n - 1, full=True)
    mine = {x["id"]: x["max_sim"]
            for x in result["per_item"] + result["failed_items"]}
    over = {i: mine[i] for i in selected_ids if mine[i] >= THRESHOLD}
    sel_sims = [mine[i] for i in selected_ids]
    return {
        "holdout": n,
        "reference_docs_full": result["reference_docs"],
        "reference_corpus": result["reference_corpus"],
        "candidates": result["candidates"],
        "failed_full": result["failed"],
        "selected_recorded": len(selected_ids),
        "selected_over_threshold_full": over,
        "selected_max_full": max(sel_sims),
        "selected_median_full": round(statistics.median(sel_sims), 4),
        "note": "전체 참조에서 0.5 이상이 되는 채택 문항을 제외했을 때의 "
                "합격선 유지 여부는 CLASSIFIER_FREEZE_HASHES.md 0.6.1 절에 "
                "수치로 기록한다. 채택 세트 자체는 사후 변경하지 않는다.",
    }


def exit_code_for(mode, result):
    """결과를 종료코드로 바꾼다(순수 함수, 파일·문항 내용과 무관).

    후보 모드는 탈락(failed>0)이 있으면 게이트를 통과하지 못한 것이므로
    1이다. 재현 모드는 채택·탈락 집합이 기록과 같고 문항별 차이가
    알려진 어긋남 상한(0.0004) 이내일 때만 0이다. 민감도는 기록용이라
    항상 0이다(채택 세트를 사후 변경하지 않는다는 규칙과 짝)."""
    if mode == "candidates":
        return 1 if result.get("failed", 0) > 0 else 0
    if mode == "reproduce":
        ok = (result.get("selected_ids_match_recorded")
              and result.get("failed_ids_match_recorded")
              and result.get("per_item_max_diff", 1) <= 0.0004)
        return 0 if ok else 1
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidates", nargs="?", help="후보 문항 JSON 파일")
    parser.add_argument("-o", "--out", help="결과 JSON 저장 경로")
    parser.add_argument("--ref-upto", type=int,
                        help="참조 평가 문항을 홀드아웃N까지로 제한")
    parser.add_argument("--full-prototypes", action="store_true",
                        help="참조 프로토타입을 762문장 전수로 교체(민감도용)")
    parser.add_argument("--reproduce", type=int, choices=(10, 11),
                        help="홀드아웃10·11 게이트 기록 재현 대조")
    parser.add_argument("--sensitivity", type=int, choices=(10, 11),
                        help="전체 참조 기준 민감도 계산")
    args = parser.parse_args()
    if args.reproduce:
        mode = "reproduce"
        result = reproduce(args.reproduce)
    elif args.sensitivity:
        mode = "sensitivity"
        result = sensitivity(args.sensitivity)
    elif args.candidates:
        mode = "candidates"
        candidates = normalize_candidates(json.loads(
            Path(args.candidates).read_text(encoding="utf-8")))
        result = run(candidates, upto=args.ref_upto,
                     full=args.full_prototypes)
    else:
        parser.error("후보 파일 또는 --reproduce/--sensitivity가 필요합니다")
    text = json.dumps(result, ensure_ascii=False, indent=1)
    if args.out:
        Path(args.out).write_text(text + "\n", encoding="utf-8")
    print(text)
    return exit_code_for(mode, result)


if __name__ == "__main__":
    sys.exit(main())
