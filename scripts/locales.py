"""Checks assets/locales and assets/tray-menu.json, then writes them to ahk/lib/Locale.ahk.

Run after changing a desktop string or tray action. `--check` only reports stale output.
"""
import hashlib
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LOCALES = ROOT / "assets/locales"
MENU = ROOT / "assets/tray-menu.json"
TARGET = ROOT / "ahk/lib/Locale.ahk"


def quote(text):
    for old, new in (("`", "``"), ('"', '`"'), ("\n", "`n"), ("\r", "`r")):
        text = text.replace(old, new)
    return f'"{text}"'


def placeholders(text):
    return sorted(re.findall(r"\{([a-z_]+)\}", text, re.I))


def load(name):
    return json.loads((LOCALES / name).read_text(encoding="utf-8"))


def ahk_map(catalog):
    rows = ",\n".join(f"        {quote(key)}, {quote(value)}" for key, value in catalog.items())
    return f"Map(\n{rows}\n    )"


for english in sorted(LOCALES.glob("*en.json")):
    en, ar = load(english.name), load(english.name.replace("en.json", "ar.json"))
    if en.keys() != ar.keys():
        sys.exit(f"Locale keys differ in {english.name}: {sorted(en.keys() ^ ar.keys())}")
    for key, value in en.items():
        if not ar[key].strip() or placeholders(value) != placeholders(ar[key]):
            sys.exit(f"Invalid translation: {key}")

en, ar = load("desktop.en.json"), load("desktop.ar.json")
menu = json.loads(MENU.read_text(encoding="utf-8"))
seen = set()
for item in (item for group in menu for item in group):
    labels = [item["label"]] + ([item["alternate"]] if item.get("alternate") else [])
    if item["action"] in seen or any(label not in en for label in labels) or not (item.get("linux_icon") or item.get("windows_icon")):
        sys.exit(f"Invalid tray action: {item['action']}")
    seen.add(item["action"])

groups = [[item for item in group if item.get("windows_icon")] for group in menu]
windows_menu = ",\n".join(
    "        [\n" + ",\n".join(
        "            [" + ", ".join(quote(item.get(key) or "") for key in ("action", "label", "windows_icon", "alternate")) + "]"
        for item in group) + "\n        ]"
    for group in groups if group)

digest = hashlib.sha256()
for path in (LOCALES / "desktop.en.json", LOCALES / "desktop.ar.json", MENU):
    # A Windows checkout has other line endings, and the text is still the same.
    digest.update(path.read_bytes().replace(b"\r", b""))

content = f"""; Generated from assets/locales and assets/tray-menu.json. Run python scripts/locales.py.
; catalog-sha256: {digest.hexdigest()}
UiSetLanguage(language := "auto") {{
    global SmallTalkAIUiLocale
    if language = "auto"
        language := (DllCall("GetUserDefaultUILanguage", "UShort") & 0x3ff) = 1 ? "ar" : "en"
    SmallTalkAIUiLocale := language = "ar" ? "ar" : "en"
}}
UiText(id, args := unset) {{
    global SmallTalkAIUiLocale
    static english := {ahk_map(en)}
    static arabic := {ahk_map(ar)}
    if !IsSet(SmallTalkAIUiLocale)
        UiSetLanguage()
    catalog := SmallTalkAIUiLocale = "ar" ? arabic : english
    text := catalog.Has(id) ? catalog[id] : (english.Has(id) ? english[id] : id)
    output := ""
    offset := 1
    while RegExMatch(text, "\\{{([a-zA-Z_]+)\\}}", &part, offset) {{
        output .= SubStr(text, offset, part.Pos - offset)
        output .= IsSet(args) && args.Has(part[1]) ? args[part[1]] : part[0]
        offset := part.Pos + part.Len
    }}
    return output . SubStr(text, offset)
}}
UiTrayMenu() {{
    return [
{windows_menu}
    ]
}}
"""
if "--check" in sys.argv:
    if TARGET.read_text(encoding="utf-8") != content:
        sys.exit("AHK translations are stale; run python scripts/locales.py")
else:
    TARGET.write_text(content, encoding="utf-8", newline="\n")
print("PASS locale keys, placeholders and AHK translations")
