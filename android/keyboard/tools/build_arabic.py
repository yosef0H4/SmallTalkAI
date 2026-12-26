#!/usr/bin/env python3
"""Build the Arabic word list and word model (SmallTalkAI's addition to DevBoard's tools).

Usage: tools/build_arabic.py main_ar.combined ara_sentences.tsv[.bz2] sentence-collector.txt

Inputs
  - main_ar.combined: Arabic words with frequencies from the Leipzig Corpora Collection (CC BY 4.0), as
    published with HeliBoard's aosp-dictionaries and used by My Board
  - Tatoeba's Arabic export (id <TAB> ara <TAB> text), CC BY 2.0 FR, https://tatoeba.org
  - Common Voice's Arabic sentence collection (one sentence per line), CC0

Outputs
  - src/main/assets/dict/ar_words.txt    word <TAB> tier, sorted by folded spelling, tier, spelling
  - src/main/assets/dict/ar_ngrams.bin   the word model, in build_ngrams.py's format, over folded spellings
  - src/test/resources/glide/heldout_arabic.tsv   sentences never counted (CRC-32 % 50 == 7)

Folding is Letters.fold: every alif is one letter, and hamza on waw or ya is that letter. People type
الى for إلى; the dictionary writes the hamza back.
"""
import bz2
import collections
import math
import os
import random
import re
import sys
import zlib

import build_ngrams as ng

HERE = os.path.dirname(os.path.abspath(__file__))
MAIN = os.path.join(HERE, "..", "src", "main", "assets", "dict")
HELDOUT = os.path.join(HERE, "..", "src", "test", "resources", "glide", "heldout_arabic.tsv")

WORDS = 100_000
TIERS = ((4_000, 10), (12_000, 20), (45_000, 35), (65_000, 40), (WORDS, 50))
LETTERS = "ءؤئابةتثجحخدذرزسشصضطظعغفقكلمنهوىيأإآ"
WORD = re.compile(f"[{LETTERS}]+")
MARKS = re.compile("[\u064b-\u065f\u0670\u0640]")
TOKEN = re.compile(f"[{LETTERS}ٱ]+|[0-9٠-٩a-zA-Z]+|[.!?؟]+")
FOLD = str.maketrans("أإآٱؤئ", "اااا" + "وي")


def fold(word):
    return word.translate(FOLD)


def tokens(text):
    for t in TOKEN.findall(MARKS.sub("", text)):
        if t[0] in ".!?؟":
            yield "<s>"
        elif t[0] in "ٱ" + LETTERS:
            yield t
        else:
            yield None


def read_list(path):
    words = {}
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            m = re.match(r" word=([^,]+),f=(\d+)", line)
            if m and WORD.fullmatch(m[1]):
                words[m[1]] = max(words.get(m[1], 0), int(m[2]))
    return words


def read_sentences(tatoeba, collected):
    """Each sentence once, with its weight: Tatoeba's are everyday speech and count double."""
    seen, kept, held = set(), [], []
    opener = bz2.open if tatoeba.endswith(".bz2") else open
    with opener(tatoeba, "rt", encoding="utf-8") as fh:
        rows = [(2, line.rstrip("\n").split("\t")[-1]) for line in fh]
    with open(collected, encoding="utf-8") as fh:
        rows += [(1, line.strip()) for line in fh]
    for weight, text in rows:
        toks = tuple(tokens(text))
        if not toks or toks in seen:
            continue
        seen.add(toks)
        if zlib.crc32(" ".join(t or "0" for t in toks).encode()) % 50 == 7:
            held.append(toks)
        else:
            kept.append((weight, toks))
    return kept, held


def main():
    listed = read_list(sys.argv[1])
    sentences, held = read_sentences(sys.argv[2], sys.argv[3])
    spoken = collections.Counter()
    for weight, toks in sentences:
        for t in toks:
            if t and t != "<s>":
                spoken[t] += weight

    # The list's frequencies are logarithmic. Turn them into shares by rank (Zipf), then mix both sources evenly.
    order = sorted(listed, key=lambda w: -listed[w])
    by_f = collections.defaultdict(list)
    for rank, w in enumerate(order, 1):
        by_f[listed[w]].append(rank)
    share = {f: 1 / (sum(r) / len(r)) for f, r in by_f.items()}
    norm = sum(share[f] for f in listed.values())
    total = sum(spoken.values())
    count = {w: share[f] / norm * total for w, f in listed.items()}
    for w, c in spoken.items():
        if w in count or (c >= 6 and WORD.fullmatch(w) and len(w) > 1):
            count[w] = count.get(w, 0.0) + c

    # A bare spelling is dropped when the same word with its hamza is about as common: it is the lazy way to type it.
    groups = collections.defaultdict(list)
    for w in count:
        groups[fold(w)].append(w)
    lazy = {}
    for key, ws in groups.items():
        best = max(ws, key=count.get)
        for w in ws:
            marked = sum(ch in "أإآؤئ" for ch in w)
            fuller = [o for o in ws if sum(ch in "أإآؤئ" for ch in o) > marked and count[o] >= 0.5 * count[w]]
            if fuller:
                lazy[w] = max(fuller, key=count.get)
            elif w != best and count[w] < 0.02 * count[best]:
                lazy[w] = best
    for w, to in lazy.items():
        while to in lazy:
            to = lazy[to]
        count[to] += count.pop(w)

    ranked = sorted((w for w in count if len(w) > 1 or w == "و"), key=lambda w: (-count[w], w))[:WORDS]
    tier = {}
    for rank, w in enumerate(ranked):
        tier[w] = next(t for limit, t in TIERS if rank < limit)
    os.makedirs(MAIN, exist_ok=True)
    with open(os.path.join(MAIN, "ar_words.txt"), "w", encoding="utf-8", newline="\n") as fh:
        for w in sorted(tier, key=lambda w: (fold(w), tier[w], -count[w], w)):
            fh.write(f"{w}\t{tier[w]}\n")

    vocab = {fold(w) for w in tier}
    uni, bi = collections.Counter(), collections.Counter()
    for w in ranked:
        uni[fold(w)] += count[w]
    for weight, toks in sentences:
        prev = "<s>"
        for t in toks:
            t = t if t in (None, "<s>") else fold(t)
            if t == "<s>" or t is None or t not in vocab:
                prev = "<s>" if t == "<s>" else None
                continue
            if prev is not None:
                bi[(prev, t)] += weight
            prev = t
    frequent = {k for k, c in bi.items() if c >= ng.TRI_MIN_CONTEXT}
    tri = collections.Counter()
    for weight, toks in sentences:
        p2, p1 = None, "<s>"
        for t in toks:
            t = t if t in (None, "<s>") else fold(t)
            if t == "<s>" or t is None or t not in vocab:
                p2, p1 = None, "<s>" if t == "<s>" else None
                continue
            if p2 is not None and p1 is not None and (p2, p1) in frequent:
                tri[(p2, p1, t)] += weight
            p2, p1 = p1, t
    uni = collections.Counter({w: max(1, round(c)) for w, c in uni.items()})
    ng.write_model(os.path.join(MAIN, "ar_ngrams.bin"), uni, bi, tri)

    random.Random(7).shuffle(held)
    rows = [" ".join(t for t in toks if t != "<s>") for toks in held
            if None not in toks and toks.count("<s>") <= 1 and 3 <= sum(t != "<s>" for t in toks) <= 12]
    with open(HELDOUT, "w", encoding="utf-8", newline="\n") as fh:
        fh.write("# Tatoeba (CC BY 2.0 FR) and Common Voice (CC0) sentences, held out of ar_ngrams.bin.\n")
        fh.writelines(r + "\n" for r in rows[:1500])
    covered = [t for r in rows for t in r.split()]
    known = sum(fold(t) in vocab for t in covered) / len(covered)
    print(f"{len(tier)} words, {len(lazy)} lazy spellings dropped, {len(rows)} held-out sentences, {known:.1%} of their words known")


if __name__ == "__main__":
    main()
