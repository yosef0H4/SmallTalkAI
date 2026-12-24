#!/usr/bin/env python3
"""Score real cleanup answers from the provider in the ignored local .env."""
import os
from pathlib import Path
import tempfile

from settings_api import ROOT, Settings, private

CASES = (
    {
        "name": "semantic near-sound",
        "input": "I need to sea whether the backup finished",
        "required": ("see whether",),
        "forbidden": ("sea whether",),
    },
    {
        "name": "verb near-sound",
        "input": "Please right the changes to the configuration file",
        "required": ("write the changes",),
        "forbidden": ("right the changes",),
    },
    {
        "name": "grammar and homophone",
        "input": "There planning to update they're application tomorrow",
        "required": ("they're planning", "their application"),
        "forbidden": ("there planning", "they're application"),
    },
    {
        "name": "compound recognition",
        "input": "Open the source cold repository and review the latest pool request",
        "required": ("source code repository", "pull request"),
        "forbidden": ("source cold", "pool request"),
    },
    {
        "name": "preserve plausible wording",
        "input": "The blue folder is beside the monitor",
        "required": ("blue folder", "beside the monitor"),
        "forbidden": (),
    },
)


def main():
    if not (ROOT / ".env").is_file():
        raise SystemExit(".env is missing; copy .env.example and fill it first")
    for name in ("SMALLTALKAI_AI_API_KEY", "SMALLTALKAI_AI_BASE_URL", "SMALLTALKAI_AI_MODEL"):
        os.environ.pop(name, None)
    passed = 0
    with tempfile.TemporaryDirectory(prefix="smalltalkai-cleanup-live-") as temp, Settings(private(Path(temp))) as api:
        for case in CASES:
            answer = api("cleanup-action", action="test", transcript=case["input"])
            answer = answer.get("result", answer)
            folded = answer["text"].casefold()
            ok = all(value in folded for value in case["required"]) and not any(value in folded for value in case["forbidden"])
            passed += ok
            print(f"{'PASS' if ok else 'FAIL'}: {case['name']} ({answer['latency_ms']} ms)")
            print(f"  input:  {case['input']}\n  output: {answer['text']}")
    print(f"SCORE: {passed}/{len(CASES)}")
    raise SystemExit(passed != len(CASES))


if __name__ == "__main__":
    main()
