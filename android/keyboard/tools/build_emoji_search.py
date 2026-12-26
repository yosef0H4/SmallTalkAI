#!/usr/bin/env python3
"""Build assets/emoji/search.txt: the words that find each emoji, in English and Arabic (SmallTalkAI's addition).

Usage: tools/build_emoji_search.py FOLDER, holding CLDR's annotations-en.xml, annotations-ar.xml and their
annotations-derived-*.xml (Unicode License V3), and emojilib's emoji-en-US.json (MIT License, Mu-An Chiou), which
knows what people call an emoji besides its name.

tools/emoji_words.txt adds, by hand, what people type when they do not know the name ("idk", "embarrassed", "زعلان"),
the most used emoji first: those come first here too, which is how the keyboard knows them.

One line an emoji of emoji.txt: emoji <TAB> its names <TAB> its other words, separated by spaces, folded as
Letters.fold does.
"""
import json
import os
import re
import sys
import xml.etree.ElementTree as ET

ASSETS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "src", "main", "assets", "emoji")
FOLD = str.maketrans("أإآٱؤئ", "ااااوي")
MARKS = re.compile("[\u064b-\u065f\u0670\u0640]")
WORD = re.compile(r"[a-z0-9]+|[ء-ي]+")


def words(text):
    return WORD.findall(MARKS.sub("", text.lower()).translate(FOLD).replace("'", "").replace("’", ""))


names, others = {}, {}
for lang in ("en", "ar"):
    for kind in ("annotations", "annotations-derived"):
        for a in ET.parse(os.path.join(sys.argv[1], f"{kind}-{lang}.xml")).getroot().iter("annotation"):
            into = names if a.get("type") == "tts" else others
            into.setdefault(a.get("cp"), []).extend(words(a.text or ""))
said = json.load(open(os.path.join(sys.argv[1], "emoji-en-US.json"), encoding="utf-8"))
said = {e.replace("\ufe0f", ""): words(" ".join(w for w in all if re.search("[a-z]", w)).replace("_", " ")) for e, all in said.items()}
by_hand = {}
for line in open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "emoji_words.txt"), encoding="utf-8"):
    e, _, rest = line.strip().partition(" ")
    by_hand[e.replace("\ufe0f", "")] = words(rest)
rank = {e: i for i, e in enumerate(by_hand)}
found = []
for line in open(os.path.join(ASSETS, "emoji.txt"), encoding="utf-8"):
    e = line.rstrip("\n").split("\t")[0]
    if not e or e.startswith("= "):
        continue
    key = e.replace("\ufe0f", "")
    name = list(dict.fromkeys(names.get(key, [])))
    # What was written by hand comes first: it is what people mean.
    rest = [w for w in dict.fromkeys(by_hand.get(key, []) + others.get(key, []) + said.get(key, [])) if w not in name]
    if name or rest:
        found.append((rank.pop(key, len(by_hand)), f"{e}\t{' '.join(name)}\t{' '.join(rest)}\n"))
if rank:
    sys.exit(f"not in emoji.txt: {' '.join(rank)}")
found.sort(key=lambda it: it[0])
out = [f"{len(by_hand)}\n"] + [line for _, line in found]
with open(os.path.join(ASSETS, "search.txt"), "w", encoding="utf-8", newline="\n") as fh:
    fh.writelines(out)
print(len(found), "emoji")
