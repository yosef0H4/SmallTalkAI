# Skill: add a SmallTalkAI setting

1. `src/config.rs`: field, default and checks. There is one `config.json`, which people may edit by hand.
2. `settings/src/pages.rs`: the control, inside a `section`. Add its key to that area in `AREAS` and to the page's list in `PAGES`, so both "Reset" buttons work, and its name to `NAMES`, so search finds it.
3. `settings/src/platform.rs`: only if a platform must leave it out.
4. `assets/locales/en.json` and `ar.json`: plain words, then `python scripts/locales.py`.
5. `ahk/lib/Config.ahk`: only if the Windows shell reads it.
6. The process that uses it: apply it live, or restart the worker.
7. Rust tests and `docs/configuration.md`.

Keep API keys in the system's vault, never in `config.json`.
